/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! `golf-live`, installed as `golf`, builds CAD models, analyses saved geometry and serves project pages.

mod assembly_compare;
mod build_graph;
mod build_id;
mod bundle;
mod first_frame;
mod folder;
mod guidance;
mod live;
mod model_artifacts;
mod page;
mod part_builds;
mod pick;
mod pick_png;
mod project;
mod render;
mod renderer_stage;
mod runtime;
mod selections;
mod server;
mod settings;
mod setup;
mod site;
mod worker;

#[cfg(test)]
mod skill_commands_test;

use std::cell::RefCell;
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::atomic::AtomicBool;

use clap::Args;
use clap::CommandFactory;
use clap::FromArgMatches;
use clap::Parser;
use clap::Subcommand;
use golf_live_protocol::IMAGE_SIZES;
use golf_live_protocol::Phase;
use serde_json::Value;
use serde_json::json;

use crate::project::Project;
use crate::server::Server;
use crate::settings::Given;
use crate::settings::Settings;

#[derive(Parser)]
#[command(
    name = "golf",
    bin_name = "golf",
    version,
    about = "Runs golf CAD scripts for an agent",
    after_help = "Run CAD commands directly; `golf setup --check` checks what the \
        session can show the user. \
        `golf docs` lists plugin skills and references. `golf docs <skill>` returns its SKILL.md; \
        `golf docs <skill>/<path>` returns a reference or session file. The short topics \
        `api`, `workflow`, `compare`, `ids`, `errors`, `saved-models` and `live` \
        return plugin references without requiring setup."
)]
struct Cli {
    #[command(flatten)]
    options: Options,
    #[command(subcommand)]
    command: Command,
}

/// Settings for this command; each also has an environment variable and a key in
/// the `[tool.golf.settings]` table in `pyproject.toml`.
#[derive(Args)]
#[command(next_help_heading = "Settings")]
struct Options {
    /// The project folder.
    #[arg(long, global = true, default_value = ".")]
    project: PathBuf,
    /// The worker's memory limit, such as 8GiB, or off. Default: 3/4 of physical memory at or
    /// below 8GiB, ramping to 1/2 at 16GiB and above.
    #[arg(long, global = true)]
    memory_limit: Option<String>,
    /// Seconds for parsing a script and checking its imports.
    #[arg(long, global = true)]
    timeout_prepare: Option<String>,
    /// Seconds for the script to run.
    #[arg(long, global = true)]
    timeout_script: Option<String>,
    /// Seconds for each part's validation report.
    #[arg(long, global = true)]
    timeout_validate: Option<String>,
    /// Seconds for each part's metrics.
    #[arg(long, global = true)]
    timeout_measure: Option<String>,
    /// Seconds for meshing each part.
    #[arg(long, global = true)]
    timeout_mesh: Option<String>,
    /// Seconds for writing STEP.
    #[arg(long, global = true)]
    timeout_step: Option<String>,
    /// Seconds for drawing images.
    #[arg(long, global = true)]
    timeout_render: Option<String>,
    /// Seconds for writing and checking exported files.
    #[arg(long, global = true)]
    timeout_export: Option<String>,
    /// Seconds for the entire STEP assembly comparison, including reads and report serialization.
    #[arg(long, global = true)]
    timeout_compare: Option<String>,
    /// The CPU renderer: cpu (golf_render), or none. `golf render --cpu-fallback` uses golf_render
    /// last, and scripts' `render()` use it.
    #[arg(long, global = true)]
    renderer: Option<String>,
    /// Runs the command in a new worker, where the live page's process would run it on the worker
    /// it holds. Each other command starts its own worker anyway.
    #[arg(long, global = true)]
    fresh_worker: bool,
}

#[derive(Subcommand)]
enum ReportCommand {
    List,
    Remove { name: String },
}

#[derive(Args)]
struct ModelFunction {
    /// Project target, Python module:function or file.py:function.
    entry: Option<String>,
    /// Input artifact, or argument=artifact for named inputs.
    #[arg(long = "model")]
    models: Vec<String>,
    /// Override a function argument with name=value.
    #[arg(long = "param")]
    params: Vec<String>,
    /// Output artifact or report directory.
    #[arg(long, conflicts_with = "scratch")]
    out: Option<PathBuf>,
    /// Return an analysis to this command only; do not publish it.
    #[arg(long)]
    scratch: bool,
}

impl ModelFunction {
    fn execute(&self, operation: &str, root: &std::path::Path, settings: &Settings) -> ExitCode {
        if self.scratch {
            if operation != "analyse" {
                eprintln!("golf build: --scratch is only available for analyse");
                return ExitCode::FAILURE;
            }
            if let Some(name) = self.entry.as_deref().filter(|name| !name.contains(':'))
                && (!self.models.is_empty() || !self.params.is_empty())
            {
                eprintln!("{name} takes its inputs and parameters from pyproject.toml");
                return ExitCode::FAILURE;
            }
            return print_project_result(
                "analyse --scratch",
                build_graph::Request::new("scratch", root, settings).run(self, None),
            );
        }
        let script = build_graph::Script::read(root, self.entry.as_deref());
        // The page names the run by its script's file.
        let mut arguments = json!({});
        if let Some(entry) = &self.entry {
            arguments["entry"] = json!(entry);
        }
        if let Some(script) = &script {
            arguments["script"] = json!(script.path);
        }
        let code = project_activity(
            operation,
            root,
            settings,
            &arguments,
            script.as_ref().and_then(|script| script.about.as_deref()),
            |feed| {
                build_graph::Request::new(operation, root, settings)
                    .feed(feed)
                    .run(self, None)
            },
            |_, _| Ok(()),
        );
        if let Some(hint) = script.as_ref().and_then(build_graph::Script::hint) {
            eprintln!("golf {operation}: {hint}");
        }
        code
    }
}

fn cache_command(action: &str, root: &std::path::Path, settings: &Settings) -> ExitCode {
    let args = ModelFunction {
        entry: Some(action.to_owned()),
        models: Vec::new(),
        params: Vec::new(),
        out: None,
        scratch: false,
    };
    let result = build_graph::Request::new("cache", root, settings)
        .run(&args, None)
        .and_then(|mut value| {
            if action == "prune" {
                let pruned = model_artifacts::prune_page_files(root)?;
                value["page_files"] = json!({
                    "removed_entries": pruned.removed_entries,
                    "removed_files": pruned.removed_files,
                    "removed_bytes": pruned.removed_bytes,
                });
                value["part_changes"] = json!({
                    "removed_pair_results": pruned.removed_pair_results,
                    "removed_bytes": pruned.removed_pair_bytes,
                    "removed_snapshots": pruned.removed_snapshots,
                    "removed_before": pruned.removed_before,
                });
            }
            Ok(value)
        });
    print_project_result("cache", result)
}

fn print_project_result(operation: &str, result: anyhow::Result<Value>) -> ExitCode {
    match result {
        Ok(value) => {
            println!("{value:#}");
            ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("golf {operation}: {error:#}");
            ExitCode::FAILURE
        }
    }
}

/// The outcome of a command that failed with `error`: its error reply where it has one, so a
/// modelling error keeps its kind and entities.
fn failed_outcome(operation: &str, error: anyhow::Error) -> server::Outcome {
    match error.downcast::<golf_live_protocol::ErrorReply>() {
        Ok(reply) => reply.into(),
        Err(error) => {
            eprintln!("golf {operation}: {error:#}");
            golf_live_protocol::ErrorReply::new(
                golf_live_protocol::ErrorKind::Script,
                format!("{operation} failed"),
            )
            .into()
        }
    }
}

/// The lines a failed command prints on stderr for its error reply: its message, then a modelling
/// error's detail as one JSON line.
fn failure_lines(operation: &str, error: &Value) -> Vec<String> {
    let message = error["message"]
        .as_str()
        .map(|message| format!("golf {operation}: {message}"));
    let golf = (!error["golf"].is_null()).then(|| json!({"golf": error["golf"]}).to_string());
    message.into_iter().chain(golf).collect()
}

/// Only the fields Live needs to present the result, including the private draw keys.
fn activity_reply(operation: &str, reply: &Value) -> Value {
    let mut activity = json!({});
    for field in [
        "artifact",
        "fingerprint",
        "model_fingerprint",
        "inputs",
        "resolved_render",
    ] {
        if let Some(value) = reply.get(field) {
            activity[field] = value.clone();
        }
    }
    if operation == "inspect" {
        for (kind, field) in [("faces", "debug_record"), ("edges", "debug_face_records")] {
            if let Some(entities) = reply["entities"][kind].as_array() {
                activity["entities"][kind] = entities
                    .iter()
                    .map(|entity| json!({(field): entity[field]}))
                    .collect();
            }
        }
    }
    if operation == "contacts" {
        activity["parts"] = reply["parts"].clone();
    }
    activity
}

fn project_activity(
    operation: &str,
    root: &std::path::Path,
    settings: &Settings,
    arguments: &Value,
    about: Option<&str>,
    run: impl FnOnce(Option<&live::client::Feed>) -> anyhow::Result<Value>,
    finish: impl FnOnce(&mut Value, &server::Outcome) -> anyhow::Result<()>,
) -> ExitCode {
    let mut result = Value::Null;
    let mut error_message = None;
    // The report body and local paths belong to the caller. Activity shared
    // with a viewer only identifies the geometry produced or read.
    let outcome = live::client::report(
        root,
        live::client::session(),
        live::client::CadCommand {
            tool: operation,
            arguments,
            about,
        },
        settings,
        false,
        |feed| match run(feed) {
            Ok(reply) => {
                let activity = activity_reply(operation, &reply);
                result = reply;
                server::Outcome::ok(activity)
            }
            Err(error) => {
                if !error.is::<golf_live_protocol::ErrorReply>() {
                    error_message = Some(format!("{error:#}"));
                }
                failed_outcome(operation, error)
            }
        },
    );
    if outcome.error {
        for line in failure_lines(operation, &outcome.value["error"]) {
            eprintln!("{line}");
        }
        let mut reply = json!({ "error": outcome.value["error"] });
        if let Some(message) = error_message {
            reply["error"]["message"] = json!(message);
        }
        if let Some(cut_off) = outcome.value.get("comparisons_cut_off") {
            reply["comparisons_cut_off"] = cut_off.clone();
        }
        if let Some(warning) = outcome.value.get("live_warning") {
            reply["live_warning"] = warning.clone();
        }
        page::attach(root, &mut reply);
        println!("{reply:#}");
        return ExitCode::FAILURE;
    }
    if let Err(error) = finish(&mut result, &outcome) {
        let mut reply = match error.downcast::<golf_live_protocol::ErrorReply>() {
            Ok(error) => server::Outcome::from(error).value,
            Err(error) => json!({
                "error": {
                    "kind": "failed",
                    "message": format!("{error:#}"),
                }
            }),
        };
        for line in failure_lines(operation, &reply["error"]) {
            eprintln!("{line}");
        }
        page::attach(root, &mut reply);
        println!("{reply:#}");
        return ExitCode::FAILURE;
    }
    for field in [
        "live",
        "live_warning",
        "route_used",
        "route_failures",
        "route_note",
        "build_warning",
        "comparisons_cut_off",
    ] {
        if let Some(value) = outcome.value.get(field) {
            result[field] = value.clone();
        }
    }
    if ["build", "analyse", "features"].contains(&operation) {
        first_frame::mark_reply(root, operation, &mut result);
    }
    page::attach(root, &mut result);
    println!("{result:#}");
    ExitCode::SUCCESS
}

fn source_version() -> Option<String> {
    let executable = std::env::current_exe().ok()?;
    let version =
        std::fs::read_to_string(executable.parent()?.parent()?.join("source-version")).ok()?;
    Some(version.trim().to_owned())
}

fn project_interpreter() -> std::process::Command {
    let python = std::env::var_os("GOLF_LAUNCHER_PYTHON")
        .unwrap_or_else(|| if cfg!(windows) { "python" } else { "python3" }.into());
    std::process::Command::new(python)
}

fn project_python(module: &str) -> std::process::Command {
    let mut command = project_interpreter();
    command.args([
        if source_version().is_some() {
            "-P"
        } else {
            "-I"
        },
        "-m",
        module,
    ]);
    command
}

fn project_status(mut child: std::process::Command) -> ExitCode {
    child.stderr(std::process::Stdio::inherit());
    match child.output() {
        Ok(output) if output.status.success() => {
            match serde_json::from_slice::<Value>(&output.stdout) {
                Ok(mut reply) => {
                    if let Some(root) = reply["project"].as_str().map(str::to_owned) {
                        first_frame::mark_reply(std::path::Path::new(&root), "init", &mut reply);
                    }
                    println!("{reply:#}");
                    ExitCode::SUCCESS
                }
                Err(error) => {
                    eprintln!("golf init: reading scaffold reply: {error}");
                    ExitCode::FAILURE
                }
            }
        }
        Ok(output) => {
            use std::io::Write;
            let _ = std::io::stdout().write_all(&output.stdout);
            ExitCode::FAILURE
        }
        Err(error) => {
            eprintln!("golf: starting the project interpreter: {error}");
            ExitCode::FAILURE
        }
    }
}

#[derive(Subcommand)]
#[allow(
    clippy::large_enum_variant,
    reason = "parsed once from the command line, so its size does not matter"
)]
enum Command {
    /// Open a private Cinema viewer for a saved model. Returns a local URL for browser automation.
    Explore { model: String },
    /// The live page for the project, served on 127.0.0.1: the model, the user's selection and
    /// a history of the CAD commands the agent runs. Where the agent can be woken, opening the
    /// page starts its next turn. With no subcommand, the same as `golf live open`.
    Live {
        /// Serves page sources from this folder and reloads the browser after edits.
        #[arg(long, global = true)]
        dev_assets: Option<PathBuf>,
        #[command(subcommand)]
        command: Option<live::client::LiveCommand>,
    },
    /// Optionally checks session capabilities and prepares page helpers for page work.
    Setup(setup::Args),
    /// The project's private ChatGPT Site, where Codex publishes golf's pages: prints the one
    /// recorded, or the name to create one with and the question to ask the user first; records
    /// the one create_site made.
    Site(site::Args),
    /// Publishes the live page on a Claude artifact and records its updates.
    Page {
        #[command(subcommand)]
        command: page::Command,
    },
    /// Initialize a Python CAD project from scratch or from one or two STEP inputs.
    Init {
        /// A destination directory alone, or up to two STEP files.
        #[arg(num_args = 0..=2)]
        inputs: Vec<PathBuf>,
        /// Destination when importing STEP files.
        #[arg(long)]
        directory: Option<PathBuf>,
        /// Dedicated project environment to reuse.
        #[arg(long)]
        venv: Option<PathBuf>,
    },
    /// Call a Python build function and publish its model artifact.
    Build(ModelFunction),
    /// Call a Python analysis function on previously built model artifacts.
    #[command(visible_alias = "analyze")]
    Analyse(ModelFunction),
    /// List published reports or remove one without changing its declaration.
    Report {
        #[command(subcommand)]
        action: ReportCommand,
    },
    /// Capture the last published model, list snapshots, or remove a snapshot.
    Snapshot {
        /// Model target, list, or remove.
        target: String,
        /// Snapshot name for remove.
        name: Option<String>,
        #[arg(long = "as")]
        snapshot_name: Option<String>,
        #[arg(long)]
        replace: bool,
    },
    /// Lists the project's models, analyses and snapshots: each one's entry, parameters, inputs,
    /// output and last build, read from pyproject.toml without running Python.
    Targets {
        /// The listing as JSON.
        #[arg(long, conflicts_with = "tree")]
        json: bool,
        /// Each target with its inputs below it, as a dependency tree.
        #[arg(long)]
        tree: bool,
    },
    /// Inspect intermediate disk use or prune rebuildable pickles.
    Cache {
        #[arg(value_parser = ["status", "prune"])]
        action: String,
    },
    /// Compares two STEP assembly revisions inside the project.
    CompareAssemblies(assembly_compare::Args),
    /// Lists a part's faces, edges and vertices.
    Inspect {
        /// Model artifact directory. Defaults to the configured model.
        #[arg(long)]
        model: Option<PathBuf>,
        /// The part's name, as shown.
        part: String,
        /// Only this entity: a stable id such as `Face#3@<history>` from inspect or features, or a
        /// selection's JSON from pick or inspect; repeat for several. A selection must be of this
        /// part's placement. A record key such as Face(3v1) is refused: use --debug-record-key.
        #[arg(long = "id")]
        ids: Vec<String>,
        /// For diagnostics only: the entity with this record key, such as 'Face(3v1)', in this
        /// part as the saved model has it now. The reply gives its stable id and selection where
        /// it has them; a record key is not a reference to keep. Repeat for several.
        #[arg(long = "debug-record-key")]
        debug_record_keys: Vec<String>,
        /// Counts by kind in place of the listing.
        #[arg(long)]
        summary: bool,
    },
    /// Lists a part's holes and thin walls.
    Features {
        /// Model artifact directory. Defaults to the configured model.
        #[arg(long)]
        model: Option<PathBuf>,
        /// The part's name, as shown.
        part: String,
    },
    /// Gives a part's validation report.
    Validate {
        /// Model artifact directory. Defaults to the configured model.
        #[arg(long)]
        model: Option<PathBuf>,
        /// The part's name, as shown.
        part: String,
        /// The mesh's chord tolerance in millimetres.
        #[arg(long)]
        chord: Option<f64>,
    },
    /// Which parts touch, overlap or are near each other, and how.
    Contacts {
        /// Model artifact directory. Defaults to the configured model.
        #[arg(long)]
        model: Option<PathBuf>,
        /// A part to check against the others given; repeat for several. Default: every part.
        #[arg(long = "part")]
        parts: Vec<String>,
        /// A part, a part and some of its faces as PART:Face#3@HISTORY,Face#4@HISTORY, or faces of
        /// one part as a selection's JSON from pick or inspect, or a JSON list of them, to measure
        /// between; give it twice, in place of --part. A record key such as Face(3v1) is refused.
        #[arg(long, num_args = 1, value_parser = selection)]
        between: Vec<Value>,
        /// Also list parts and faces this many millimetres apart or nearer.
        #[arg(long)]
        within: Option<f64>,
        /// List every pair of faces of each pair of parts, in place of at most eight.
        #[arg(long)]
        all: bool,
    },
    /// Identify geometry in an original render PNG and save a highlighted copy.
    Pick(pick::Args),
    /// Draws parts with Cinema JS: on a page the user has open and in front, else on the headless
    /// page `golf live open` keeps, else in a one-off headless Chrome, Chromium or Edge that this
    /// command starts and stops. A headless browser uses the GPU where it can and SwiftShader on the
    /// CPU where it cannot. The result's `renderer.source` says which drew the images (`live page`,
    /// `headless live page`, `headless browser` or golf_render), and `renderer.skipped` why each
    /// one before it did not. GOLF_RENDER_BROWSER chooses the browser, or none for no browser.
    Render {
        /// A part to draw; repeat for several. Default: every part.
        #[arg(long = "part")]
        parts: Vec<String>,
        /// front, back, left, right, top, bottom, iso, or x,y,z: the direction the camera looks
        /// along, not where it stands. 0,0,-1 looks down from above, 0,0,1 looks up from below, and
        /// iso is -1,1,-1. Repeat for several views. Default: iso, or top, front, right and iso with
        /// --sheet.
        #[arg(long = "view", allow_hyphen_values = true)]
        views: Vec<String>,
        /// A face or edge to draw in the highlight colour: a stable id such as `Face#3@<history>`,
        /// or a selection's JSON from pick or inspect, which names one placement; repeat for
        /// several. An id more than one drawn part has is refused, so draw one of them with --part
        /// or give its selection. A record key such as Face(3v1) is refused.
        #[arg(long)]
        highlight: Vec<String>,
        /// A part to draw see-through, so that the parts behind it show; repeat for several.
        #[arg(long)]
        faint: Vec<String>,
        /// A part not to draw; repeat for several.
        #[arg(long)]
        hidden: Vec<String>,
        /// A part with highlighted faces to draw solid; repeat for several. Without it, a part
        /// with highlighted faces is drawn see-through, with those faces solid.
        #[arg(long)]
        opaque: Vec<String>,
        /// A part to fill the image with, as a close-up; repeat for several. The other drawn parts
        /// are still drawn, and may fall outside the image. Default: every part not hidden.
        #[arg(long)]
        frame: Vec<String>,
        /// A box to fill the image with, as x_min,y_min,z_min,x_max,y_max,z_max in millimetres, in
        /// place of --frame.
        #[arg(long, value_parser = frame_box, allow_hyphen_values = true, conflicts_with = "frame")]
        frame_box: Option<[f64; 6]>,
        /// A section view plane nx,ny,nz,d, which keeps n·p >= d; repeat for up to three planes.
        /// It changes the picture only, not the model.
        #[arg(long = "section", value_parser = section_plane, allow_hyphen_values = true)]
        section: Vec<[f64; 4]>,
        /// Show a hole or wall from features as PART:Hole(1v3) or PART:Wall(1v3); repeat.
        #[arg(long = "show-feature", value_parser = feature_selection)]
        show_features: Vec<golf_live_protocol::FeatureSelection>,
        /// Draw what the section view clips away faintly.
        #[arg(long)]
        section_ghost: bool,
        /// Also draws the edges behind faces, dashed and lighter.
        #[arg(long)]
        show_hidden_edges: bool,
        /// Width and height, such as 800x600.
        #[arg(long, value_parser = image_size)]
        size: Option<[u32; 2]>,
        /// All views tiled in one image.
        #[arg(long)]
        sheet: bool,
        /// Model artifact directory. Defaults to the configured model.
        #[arg(long)]
        model: Option<PathBuf>,
        /// Destination directory. Defaults to `build/renders/<model>`.
        #[arg(long)]
        out: Option<PathBuf>,
        /// Use only where no browser can run Cinema JS (none installed, blocked or crashing): then
        /// golf_render draws the images on the CPU. Its images lack anti-aliasing, material
        /// lighting, a perspective camera, lit section caps and faint parts' back faces, and are
        /// framed tighter, so they differ from the page's.
        /// Without it, a render no browser can draw is an error that says why.
        #[arg(long)]
        cpu_fallback: bool,
        /// Omit the camera and model fingerprint for a PNG intended for sharing.
        #[arg(long)]
        no_pick_metadata: bool,
    },
    /// Writes parts as STEP, STL, GLB or Golf Transfer.
    Export {
        /// Model artifact directory. Defaults to the configured model.
        #[arg(long)]
        model: Option<PathBuf>,
        /// Destination file. Defaults to `build/exports/<model>.<format>`.
        #[arg(long)]
        out: Option<PathBuf>,
        /// step, stl, glb or transfer.
        format: Option<String>,
        /// The same as the format given first.
        #[arg(long = "format", conflicts_with = "format")]
        format_option: Option<String>,
        /// A part to export; repeat for several. Default: every part.
        #[arg(long = "part")]
        parts: Vec<String>,
        /// How threads are written: `cosmetic` keeps the cylinders plain, as notes in STEP;
        /// `modelled` cuts each groove. Default: cosmetic. Not for transfer.
        #[arg(long)]
        threads: Option<String>,
    },
    /// Writes saved model geometry and the Cinema JS runtime to a new folder.
    Bundle {
        /// A new folder to write, relative to the project folder or absolute.
        #[arg(long)]
        out: String,
        /// Saved model folder. Defaults to the configured project model.
        #[arg(long)]
        model: Option<PathBuf>,
        /// Local WASM copies: both, binary or base64. Does not change npm runtime loading.
        #[arg(long, default_value = "both", value_parser = ["both", "binary", "base64"])]
        wasm: String,
        /// Include the runtime for an offline HTTP-served handoff (downloads on first use).
        #[arg(long, value_parser = ["bundled"])]
        runtime: Option<String>,
    },
    /// The project, its versions and settings, with the detected harness and its completed
    /// session profile (null if unknown or not set up).
    Context,
    /// Returns a plugin skill's SKILL.md, a reference or session file, or a short topic alias.
    Docs {
        /// A plugin skill, a skill-relative file path, or a short topic; lists them when omitted.
        section: Option<String>,
        /// The same as the section given first.
        #[arg(long = "section", conflicts_with = "section")]
        section_option: Option<String>,
        /// The reply as JSON.
        #[arg(long)]
        json: bool,
    },
}

#[derive(Debug, thiserror::Error)]
#[error(
    "{0:?} is not a width and height such as 800x600, each from {min} to {max}",
    min = IMAGE_SIZES.start(),
    max = IMAGE_SIZES.end()
)]
struct SizeError(String);

#[derive(Debug, thiserror::Error)]
#[error("{0:?} is not six numbers, x_min,y_min,z_min,x_max,y_max,z_max")]
struct BoxError(String);

fn frame_box(text: &str) -> Result<[f64; 6], BoxError> {
    text.split(',')
        .map(|n| n.trim().parse::<f64>())
        .collect::<Result<Vec<_>, _>>()
        .ok()
        .and_then(|v| v.try_into().ok())
        .ok_or_else(|| BoxError(text.to_owned()))
}

#[derive(Debug, thiserror::Error)]
#[error("{0:?} is not four numbers, nx,ny,nz,d")]
struct PlaneError(String);

fn section_plane(text: &str) -> Result<[f64; 4], PlaneError> {
    text.split(',')
        .map(|n| n.trim().parse::<f64>())
        .collect::<Result<Vec<_>, _>>()
        .ok()
        .and_then(|v| v.try_into().ok())
        .ok_or_else(|| PlaneError(text.to_owned()))
}

fn image_size(text: &str) -> Result<[u32; 2], SizeError> {
    let (w, h) = text
        .split_once('x')
        .ok_or_else(|| SizeError(text.to_owned()))?;
    match [w, h].map(|n| n.parse::<u32>().ok().filter(|n| IMAGE_SIZES.contains(n))) {
        [Some(w), Some(h)] => Ok([w, h]),
        _ => Err(SizeError(text.to_owned())),
    }
}

fn given(options: &Options) -> Given {
    let timeouts = [
        (Phase::Prepare, &options.timeout_prepare),
        (Phase::Script, &options.timeout_script),
        (Phase::Validate, &options.timeout_validate),
        (Phase::Measure, &options.timeout_measure),
        (Phase::Mesh, &options.timeout_mesh),
        (Phase::Step, &options.timeout_step),
        (Phase::Render, &options.timeout_render),
        (Phase::Export, &options.timeout_export),
        (Phase::Compare, &options.timeout_compare),
    ];
    [
        ("memory-limit".to_owned(), &options.memory_limit),
        ("renderer".to_owned(), &options.renderer),
    ]
    .into_iter()
    .chain(timeouts.map(|(phase, value)| (phase.setting(), value)))
    .filter_map(|(key, value)| Some((key, value.clone()?)))
    .collect()
}

#[derive(Debug, thiserror::Error)]
#[error("{0}")]
struct SelectionError(String);

#[derive(Debug, thiserror::Error)]
#[error("give PART:Hole(1v3) or PART:Wall(1v3)")]
struct FeatureSelectionError;

fn feature_selection(
    text: &str,
) -> Result<golf_live_protocol::FeatureSelection, FeatureSelectionError> {
    let (part, id) = text.split_once(':').ok_or(FeatureSelectionError)?;
    if part.is_empty()
        || !(id.starts_with("Hole(") || id.starts_with("Wall("))
        || !id.ends_with(')')
    {
        return Err(FeatureSelectionError);
    }
    Ok(golf_live_protocol::FeatureSelection {
        part: part.into(),
        id: id.into(),
    })
}

fn selection(text: &str) -> Result<Value, SelectionError> {
    if let Some(read) = selections::read(text) {
        let read = read.map_err(|error| SelectionError(error.to_string()))?;
        return Ok(json!({ "selections": read }));
    }
    // A record key is looked for too, to refuse it with how to give the face instead.
    let separator = text.rfind(":Face#").max(text.rfind(":Face("));
    let (part, faces) = match separator {
        Some(at) => (
            &text[..at],
            Some(text[at + 1..].split(',').map(str::trim).collect::<Vec<_>>()),
        ),
        None => (text, None),
    };
    if let Some(error) = faces
        .iter()
        .flatten()
        .find_map(|face| golf_session::public_entity_id(face).err())
    {
        return Err(SelectionError(error.to_string()));
    }
    match part.is_empty() {
        true => Err(SelectionError(format!("{text:?} names no part"))),
        false => Ok(json!({"part": part, "faces": faces})),
    }
}

/// A view given on the command line: a name, or x,y,z.
fn view(text: &str) -> Value {
    let numbers = text
        .split(',')
        .map(|n| n.trim().parse::<f64>())
        .collect::<Result<Vec<_>, _>>();
    match numbers {
        Ok(v) if v.len() == 3 => json!(v),
        _ => json!(text),
    }
}

fn tool(
    command: Command,
    root: &std::path::Path,
) -> Result<(&'static str, Value), golf_live_protocol::ErrorReply> {
    let names = |v: Vec<String>| (!v.is_empty()).then_some(v);
    Ok(match command {
        Command::CompareAssemblies(args) => ("compare_assemblies", json!(args.request(root)?)),
        Command::Inspect {
            part,
            ids,
            debug_record_keys,
            summary,
            ..
        } => {
            if let Some(error) = debug_record_keys
                .iter()
                .find_map(|key| golf_session::debug_record_key(key).err())
            {
                return Err(golf_live_protocol::ErrorReply::new(
                    golf_live_protocol::ErrorKind::BadRequest,
                    error.to_string(),
                ));
            }
            let (ids, selections) = selections::split(ids).map_err(|error| {
                golf_live_protocol::ErrorReply::new(
                    golf_live_protocol::ErrorKind::BadRequest,
                    error.to_string(),
                )
            })?;
            (
                "inspect",
                json!({
                    "part": part,
                    "ids": names(ids),
                    "debug_record_keys": debug_record_keys,
                    "selections": selections,
                    "summary": summary,
                }),
            )
        }
        Command::Features { part, .. } => ("features", json!({"part": part})),
        Command::Validate { part, chord, .. } => {
            ("validate", json!({"part": part, "chord": chord}))
        }
        Command::Contacts {
            parts,
            between,
            within,
            all,
            ..
        } => (
            "contacts",
            json!({
                "parts": names(parts),
                "between": (!between.is_empty()).then(|| between.into_iter().map(without_nulls).collect::<Vec<_>>()),
                "within": within,
                "all": all,
            }),
        ),
        Command::Render {
            parts,
            views,
            highlight,
            faint,
            hidden,
            opaque,
            frame,
            frame_box,
            show_hidden_edges,
            section,
            show_features,
            section_ghost,
            size,
            sheet,
            ..
        } => {
            selections::split(highlight.clone()).map_err(|error| {
                golf_live_protocol::ErrorReply::new(
                    golf_live_protocol::ErrorKind::BadRequest,
                    error.to_string(),
                )
            })?;
            let mut args = json!({
                "parts": names(parts),
                "highlight": highlight,
                "faint": faint,
                "hidden": hidden,
                "opaque": opaque,
                "frame": frame,
                "frame_box": frame_box,
                "show_hidden_edges": show_hidden_edges,
                "section": section,
                "show_features": show_features,
                "section_ghost": section_ghost,
                "sheet": sheet,
            });
            if !views.is_empty() {
                args["views"] = views.iter().map(|v| view(v)).collect();
            }
            if let Some(size) = size {
                args["size"] = json!(size);
            }
            ("render", args)
        }
        Command::Explore { .. } | Command::Pick(_) | Command::Export { .. } => {
            unreachable!("handled before")
        }
        Command::Bundle {
            out, model, wasm, ..
        } => ("bundle", json!({"out": out, "model": model, "wasm": wasm})),
        Command::Context => ("context", json!({})),
        Command::Docs {
            section,
            section_option,
            json: _,
        } => ("docs", json!({"section": section.or(section_option)})),
        Command::Init { .. }
        | Command::Targets { .. }
        | Command::Snapshot { .. }
        | Command::Report { .. }
        | Command::Cache { .. }
        | Command::Build(_)
        | Command::Analyse(_)
        | Command::Setup(_)
        | Command::Site(_)
        | Command::Page { .. }
        | Command::Live { .. } => {
            unreachable!("handled before")
        }
    })
}

/// `null` arguments are left out, so each tool's defaults apply.
fn without_nulls(value: Value) -> Value {
    match value {
        Value::Object(map) => {
            Value::Object(map.into_iter().filter(|(_, v)| !v.is_null()).collect())
        }
        other => other,
    }
}

/// The exit code for a command line golf does not take. It is not 2, which Claude Code reads from
/// golf's hook as a request to wake the agent.
const USAGE_ERROR: u8 = 64;

fn main() -> ExitCode {
    // Read before anything else, so a rebuild of the distribution while golf runs cannot give
    // this process the new build's id.
    let _ = build_id::own();
    let parsed = Cli::command()
        .version(build_id::version_line())
        .try_get_matches()
        .and_then(|matches| Cli::from_arg_matches(&matches));
    let cli = match parsed {
        Ok(cli) => cli,
        Err(e) => {
            let _ = e.print();
            return match e.use_stderr() {
                true => ExitCode::from(USAGE_ERROR),
                false => ExitCode::SUCCESS,
            };
        }
    };
    if let Command::Init {
        inputs,
        directory,
        venv,
    } = &cli.command
    {
        let mut cmd = project_python("golf_live_worker.scaffold");
        cmd.arg("--project").arg(&cli.options.project);
        if let Some(dir) = directory {
            cmd.arg("--directory").arg(dir);
        }
        if let Some(env) = venv {
            cmd.arg("--venv").arg(env);
        }
        cmd.args(inputs);
        return project_status(cmd);
    }
    if let Command::Live {
        command: Some(live::client::LiveCommand::DiffParts),
        ..
    } = cli.command
    {
        return live::part_diff::child();
    }
    if let Command::Live {
        command:
            Some(live::client::LiveCommand::Hook {
                install: false,
                remove: false,
                prompt,
            }),
        ..
    } = cli.command
    {
        return live::client::hook(&cli.options.project, prompt);
    }
    if let Command::Docs {
        section,
        section_option,
        json: false,
    } = &cli.command
    {
        let section = section.as_deref().or(section_option.as_deref());
        return match guidance::docs_text(section) {
            Ok(text) => {
                print!("{text}");
                ExitCode::SUCCESS
            }
            Err(e) => {
                eprintln!("golf: {}", e.message);
                ExitCode::FAILURE
            }
        };
    }
    let root = match model_artifacts::project_root(&cli.options.project) {
        Ok(root) => live::client::plain(root),
        Err(e) => {
            eprintln!("golf: the project folder {:?}: {e}", cli.options.project);
            return ExitCode::FAILURE;
        }
    };
    let project = Project::new(root);
    if let Command::Targets { json, tree } = &cli.command {
        return match model_artifacts::targets::listing(&project.root) {
            Ok(listing) if *json => {
                println!("{listing:#}");
                ExitCode::SUCCESS
            }
            Ok(listing) if *tree => {
                print!("{}", model_artifacts::targets::tree(&listing));
                ExitCode::SUCCESS
            }
            Ok(listing) => {
                print!("{}", model_artifacts::targets::text(&listing));
                ExitCode::SUCCESS
            }
            Err(error) => {
                eprintln!("golf targets: {error:#}");
                ExitCode::FAILURE
            }
        };
    }
    if let Command::Bundle { runtime, .. } = &cli.command {
        let bundled = runtime.is_some();
        let write = || -> anyhow::Result<Value> {
            let (_, args) = tool(cli.command, &project.root)
                .map_err(|error| anyhow::anyhow!("{}", error.message))?;
            Ok(json!(bundle::write_bundle(
                &project,
                serde_json::from_value(args)?,
                bundled,
            )?))
        };
        return match write() {
            Ok(reply) => {
                println!("{reply:#}");
                ExitCode::SUCCESS
            }
            Err(error) => {
                eprintln!("golf: {error:#}");
                ExitCode::FAILURE
            }
        };
    }
    let local_only = matches!(&cli.command, Command::Docs { .. });
    let read_only = matches!(
        &cli.command,
        Command::Context
            | Command::Pick(_)
            | Command::Targets { .. }
            | Command::Docs { .. }
            | Command::Inspect { .. }
            | Command::Features { .. }
            | Command::Validate { .. }
            | Command::Contacts { .. }
            | Command::Page {
                command: page::Command::Status | page::Command::Files { .. },
            }
            | Command::Live {
                command: Some(live::client::LiveCommand::Status),
                ..
            }
    ) || matches!(&cli.command, Command::Site(args) if args.is_read_only());
    if let Command::Explore { model } = &cli.command {
        return print_project_result("explore", live::explore::open(&project, model));
    }
    if let Command::Site(args) = &cli.command {
        return site::run(&project, args);
    }
    if let Command::Page { command } = &cli.command {
        let result = match command {
            page::Command::Prepare {
                out,
                entry,
                bundled,
            } => page::prepare(
                &project,
                &project.root.join(out),
                entry.as_deref(),
                *bundled,
            ),
            page::Command::Record {
                url,
                slug,
                audience,
                title,
                confirmed_by_user,
                replace_other_session,
            } => page::record_guarded(
                &project,
                page::RecordOptions {
                    url,
                    slug: slug.as_deref(),
                    audience: audience.clone().into(),
                    title: title.as_deref(),
                    confirmed_by_user: *confirmed_by_user,
                    replace_other_session: *replace_other_session,
                },
            ),
            page::Command::Status => page::status(&project),
            page::Command::Retry => page::retry(&project),
            page::Command::Send {
                full,
                reupload,
                replace_other_session,
            } => page::send_guarded(&project.root, *full, *reupload, *replace_other_session)
                .map(|send| json!({ "page": send })),
            page::Command::Deliver { pending, uploaded } => {
                page::deliver(&project, pending, uploaded)
            }
            page::Command::Files { model } => page::files(&project, model.as_deref()),
        };
        return match result {
            Ok(reply) => {
                println!("{reply:#}");
                ExitCode::SUCCESS
            }
            Err(error) => {
                eprintln!("golf: {error}");
                ExitCode::FAILURE
            }
        };
    }
    if let Command::Setup(args) = &cli.command
        && let Some(url) = &args.page
    {
        return match page::record_guarded(
            &project,
            page::RecordOptions {
                url,
                slug: args.slug.as_deref(),
                audience: args
                    .audience
                    .clone()
                    .unwrap_or(page::AudienceArg::Private)
                    .into(),
                title: args.title.as_deref(),
                confirmed_by_user: args.confirmed_by_user,
                replace_other_session: args.replace_other_session,
            },
        ) {
            Ok(reply) => {
                println!("{reply:#}");
                ExitCode::SUCCESS
            }
            Err(error) => {
                eprintln!("golf: {error}");
                ExitCode::FAILURE
            }
        };
    }
    let file = match project.read() {
        Ok(file) => file,
        Err(e) => {
            eprintln!("golf: reading {}: {e}", project.file().display());
            return ExitCode::FAILURE;
        }
    };
    let warnings = RefCell::new(Vec::new());
    let environment = |name: &str| {
        let (value, warning) = settings::environment_value(name, &|name| std::env::var(name).ok());
        if let Some(warning) = warning {
            warnings.borrow_mut().push(warning);
        }
        value
    };
    let settings = match Settings::resolve(&given(&cli.options), &environment, &file.settings) {
        Ok(s) => s,
        Err(e) => {
            eprintln!("golf: {e}");
            return ExitCode::FAILURE;
        }
    };
    if let Command::Pick(args) = &cli.command {
        if args.no_record {
            return print_project_result("pick", pick::run(&project.root, args));
        }
        return project_activity(
            "pick",
            &project.root,
            &settings,
            &json!({}),
            None,
            |_| pick::run(&project.root, args),
            |_, _| Ok(()),
        );
    }
    if let Command::Export {
        format,
        format_option,
        model,
        out,
        parts,
        threads,
    } = &cli.command
    {
        let format = format
            .as_deref()
            .or(format_option.as_deref())
            .unwrap_or("step");
        let arguments = json!({"format":format,"parts":parts,"threads":threads});
        return project_activity(
            "export",
            &project.root,
            &settings,
            &arguments,
            None,
            |_| {
                model_artifacts::export::write(
                    &project.root,
                    model.as_deref(),
                    out.as_deref(),
                    format,
                    parts,
                    threads.as_deref(),
                )
            },
            |_, _| Ok(()),
        );
    }
    if let Command::Inspect { model, .. }
    | Command::Features { model, .. }
    | Command::Validate { model, .. }
    | Command::Contacts { model, .. } = &cli.command
    {
        let model = model.clone();
        let root = &project.root;
        let (name, arguments) = match tool(cli.command, root) {
            Ok(request) => request,
            Err(error) => {
                eprintln!("golf: {}", error.message);
                return ExitCode::FAILURE;
            }
        };
        let arguments = without_nulls(arguments);
        return project_activity(
            name,
            root,
            &settings,
            &arguments,
            None,
            |_| {
                let artifact = model_artifacts::SavedModel::read(root, model.as_deref())?;
                let mut reply = artifact.query(root, name, arguments.clone())?;
                reply["artifact"] = json!(model_artifacts::logical_name(root, &artifact.folder)?);
                Ok(reply)
            },
            |_, _| Ok(()),
        );
    }
    if let Command::Render {
        model,
        out,
        cpu_fallback,
        no_pick_metadata,
        ..
    } = &cli.command
    {
        let model = model.clone();
        let out = out.clone();
        let cpu_fallback = *cpu_fallback;
        let pick_metadata = !no_pick_metadata;
        let root = &project.root;
        let (_, arguments) = match tool(cli.command, root) {
            Ok(request) => request,
            Err(error) => {
                eprintln!("golf render: {}", error.message);
                return ExitCode::FAILURE;
            }
        };
        let arguments =
            match selections::place_highlights(root, model.as_deref(), without_nulls(arguments)) {
                Ok(arguments) => arguments,
                Err(error) => {
                    let failed = failed_outcome("render", error);
                    for line in failure_lines("render", &failed.value["error"]) {
                        eprintln!("{line}");
                    }
                    return ExitCode::FAILURE;
                }
            };
        let render = model_artifacts::model_folder(root, model.as_deref()).map(|model| {
            let folder = out.map_or_else(
                || {
                    root.join("build/renders")
                        .join(model.file_name().unwrap_or_default())
                },
                |path| root.join(path),
            );
            render::Render {
                root,
                settings: &settings,
                model,
                folder,
                arguments: arguments.clone(),
                cpu_fallback,
                pick_metadata,
                browser: std::env::var_os(render::browser::BROWSER_VARIABLE),
            }
        });
        // The history thumbnail and explicit replay need the saved model's name.
        let mut reported = arguments.clone();
        if let Ok(render) = &render
            && let Ok(Some(name)) = model_artifacts::logical_name(root, &render.model)
        {
            reported["artifact"] = json!(name);
        }
        return project_activity(
            "render",
            root,
            &settings,
            &reported,
            None,
            |_| {
                render
                    .as_ref()
                    .map_err(|error| anyhow::anyhow!("{error:#}"))?
                    .plan()
            },
            |result, outcome| match &render {
                Ok(render) => render.finish(result, outcome),
                Err(_) => Ok(()),
            },
        );
    }
    match &cli.command {
        Command::Report {
            action: ReportCommand::List,
        } => {
            return print_project_result(
                "report list",
                model_artifacts::report_inventory(&project.root)
                    .map(|reports| json!({"reports": reports})),
            );
        }
        Command::Report {
            action: ReportCommand::Remove { name },
        } => {
            return print_project_result(
                "report remove",
                model_artifacts::remove_report(&project.root, name).map(|cleanup_warning| {
                    let mut reply = json!({"removed": name,
                        "page_notice": "The page still shows the old catalog until you act on page.next (or golf page send succeeds) and check acknowledgement."});
                    if let Some(warning) = cleanup_warning {
                        reply["cleanup_warning"] = json!(warning);
                    }
                    page::attach(&project.root, &mut reply);
                    if let Some(warning) = reply["page_warning"].as_str() {
                        reply["page_warning"] = json!(format!(
                            "{warning}. The page still shows the old catalog; fix this, run golf page send, act on page.next, and check acknowledgement."
                        ));
                    }
                    reply
                }),
            );
        }
        Command::Snapshot {
            target,
            name,
            snapshot_name,
            replace,
        } => {
            return print_project_result(
                "snapshot",
                model_artifacts::snapshot(
                    &project.root,
                    target,
                    name.as_deref(),
                    snapshot_name.as_deref(),
                    *replace,
                ),
            );
        }
        Command::Cache { action } => return cache_command(action, &project.root, &settings),
        Command::Build(args) => return args.execute("build", &project.root, &settings),
        Command::Analyse(args) => return args.execute("analyse", &project.root, &settings),
        _ => {}
    }
    let _ = environment("GOLF_LIVE_WORKER");
    if let Command::Live {
        command,
        dev_assets,
    } = cli.command
    {
        let command = command.unwrap_or(live::client::LiveCommand::Open {
            no_browser: false,
            public_url: None,
        });
        return live::client::run(command, project, settings, dev_assets);
    }
    if let Command::Setup(args) = &cli.command {
        return run_setup(project, args);
    }
    let mut server = Server::new(project, settings);
    let (name, arguments) = match tool(cli.command, &server.project.root) {
        Ok(request) => request,
        Err(error) => {
            eprintln!("golf: {}", error.message);
            return ExitCode::FAILURE;
        }
    };
    let never = AtomicBool::new(false);
    let mut progress = |phase: Phase| eprintln!("golf: {}", phase.name());
    let arguments = without_nulls(arguments);
    let root = server.project.root.clone();
    let settings = server.settings.clone();
    let outcome = if local_only {
        let mut result = server.call(name, arguments.clone(), &mut progress, &never);
        result.value["worker"] = json!("local");
        result
    } else {
        live::client::report(
            &root,
            live::client::session(),
            live::client::CadCommand {
                tool: name,
                arguments: &arguments,
                about: None,
            },
            &settings,
            cli.options.fresh_worker,
            |_| server.call(name, arguments.clone(), &mut progress, &never),
        )
    };
    server.stop();
    let mut outcome = outcome;
    if !read_only {
        page::attach(&root, &mut outcome.value);
    }
    if name == "context" && !outcome.error {
        outcome.value["channel"] = json!(build_id::channel());
        let runtime = json!({
            "id": build_id::own(),
            "protocol": golf_live_protocol::PROTOCOL_VERSION,
            "channel": build_id::channel(),
            "version": std::env::var("GOLF_PROJECT_RELEASE").unwrap_or_else(|_| env!("CARGO_PKG_VERSION").to_owned()),
            "python": std::env::var_os("GOLF_LAUNCHER_PYTHON").map(PathBuf::from),
        });
        outcome.value["invoker"] = std::env::var("GOLF_INVOKING_RUNTIME")
            .ok()
            .and_then(|value| serde_json::from_str(&value).ok())
            .unwrap_or_else(|| runtime.clone());
        outcome.value["runtime"] = runtime;
        let said = setup::context(&root, &|name| std::env::var(name).ok());
        if let Value::Object(mut said) = said {
            for field in ["harness", "profile"] {
                if let Some(value) = said.remove(field) {
                    outcome.value[field] = value;
                }
            }
            if !said.is_empty() {
                outcome.value["setup"] = Value::Object(said);
            }
        }
    }
    if !outcome.error && name == "compare_assemblies" {
        first_frame::mark_reply(&root, name, &mut outcome.value);
    }
    if !warnings.borrow().is_empty() {
        let warnings = warnings.into_inner();
        match outcome.value["warnings"].as_array_mut() {
            Some(existing) => existing.extend(warnings.into_iter().map(Value::from)),
            None => outcome.value["warnings"] = json!(warnings),
        }
    }
    println!("{:#}", outcome.value);
    // A failed check fails `analyse` and `test`, though the result is not an error.
    let checks_failed = ["analyse", "test"].contains(&name) && outcome.value["passed"] == false;
    match outcome.error || checks_failed {
        true => ExitCode::FAILURE,
        false => ExitCode::SUCCESS,
    }
}

/// Run the requested diagnostics with the project interpreter.
fn run_setup(project: Project, args: &setup::Args) -> ExitCode {
    let env = |name: &str| std::env::var(name).ok();
    let Some(cache) = setup::cache_folder(&env) else {
        eprintln!(
            "golf: setup keeps its results in the user's cache folder; set HOME or LOCALAPPDATA"
        );
        return ExitCode::FAILURE;
    };
    let exe = match std::env::current_exe() {
        Ok(exe) => live::client::plain(exe.canonicalize().unwrap_or(exe)),
        Err(e) => {
            eprintln!("golf: {e}");
            return ExitCode::FAILURE;
        }
    };
    let mut run_probe = |folder: &std::path::Path| -> Result<Vec<u8>, setup::RunCheckError> {
        let failed = setup::RunCheckError::Failed;
        let output = project_interpreter()
            .arg("check.py")
            .current_dir(folder)
            .output()
            .map_err(|error| failed(format!("starting the diagnostic model: {error}")))?;
        if output.status.code() == Some(setup::STORAGE_EXIT) {
            return Err(setup::RunCheckError::Storage {
                path: folder.join("build"),
                source: std::io::Error::new(
                    std::io::ErrorKind::PermissionDenied,
                    String::from_utf8_lossy(&output.stderr).trim().to_owned(),
                ),
            });
        }
        if !output.status.success() {
            return Err(failed(format!(
                "diagnostic model failed ({}): {}",
                output.status,
                String::from_utf8_lossy(&output.stderr).trim()
            )));
        }
        Ok(output.stdout)
    };
    let root = project.root.clone();
    let mut context = setup::Setup {
        root: &root,
        exe: &exe,
        env: &env,
        cache,
        platform: (std::env::consts::OS, std::env::consts::ARCH),
        run_probe: &mut run_probe,
        runtime: None,
        live_probe: None,
    };
    let reply = setup::run(&mut context, args);
    println!("{reply:#}");
    match reply.get("error").is_some() || reply["stop"] == true {
        true => ExitCode::FAILURE,
        false => ExitCode::SUCCESS,
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::*;

    #[test]
    fn a_modelling_error_prints_its_message_and_aligned_entities_as_one_json_line() {
        let mut reply = golf_live_protocol::ErrorReply::new(
            golf_live_protocol::ErrorKind::Golf,
            "intersect: the faces did not close",
        );
        let detail = json!({
            "kind": "Failed",
            "operation": "intersect",
            "entities": ["Face#3@abc", null, "Face#3@abc"],
            "debug_record_keys": ["Face(3v1)", "Face(7v2)", "Face(3v1)"],
            "operand_indices": [0, null, 0],
        });
        reply.details.golf = Some(serde_json::from_value(detail.clone()).expect("a detail"));
        let outcome = failed_outcome("contacts", anyhow::Error::new(reply));
        assert!(outcome.error);
        assert_eq!(outcome.value["error"]["kind"], "golf");
        assert_eq!(
            failure_lines("contacts", &outcome.value["error"]),
            [
                "golf contacts: intersect: the faces did not close".to_owned(),
                json!({ "golf": detail }).to_string(),
            ]
        );
        let plain = failed_outcome("inspect", anyhow::anyhow!("Cannot read the model"));
        assert_eq!(
            failure_lines("inspect", &plain.value["error"]),
            ["golf inspect: inspect failed"]
        );
    }

    #[test]
    fn setup_takes_diagnose_alone() {
        let cli = Cli::try_parse_from(["golf", "setup", "diagnose"]);
        assert!(matches!(cli.map(|c| c.command), Ok(Command::Setup(_))));
        assert!(Cli::try_parse_from(["golf", "setup", "--check", "artifact=x"]).is_ok());
        assert!(Cli::try_parse_from(["golf", "setup", "--check", "--no-page"]).is_ok());
        assert!(Cli::try_parse_from(["golf", "setup", "--no-page"]).is_err());
        assert!(
            Cli::try_parse_from(["golf", "setup", "--check", "--no-page", "--page", "url"])
                .is_err()
        );
        assert!(Cli::try_parse_from(["golf", "setup", "--redo", "diagnose"]).is_err());
        let setup = Cli::try_parse_from([
            "golf",
            "setup",
            "--page",
            "https://claude.ai/artifact/x",
            "--slug",
            "00000000-0000-4000-8000-0000000000aa",
            "--audience",
            "users",
            "--title",
            "Stand review",
            "--confirmed-by-user",
            "--replace-other-session",
        ])
        .expect("setup accepts page record flags");
        let Command::Setup(args) = setup.command else {
            panic!("expected setup");
        };
        assert!(args.confirmed_by_user);
        assert!(args.replace_other_session);
        assert_eq!(
            args.slug.as_deref(),
            Some("00000000-0000-4000-8000-0000000000aa")
        );
        assert_eq!(args.title.as_deref(), Some("Stand review"));
        assert!(matches!(args.audience, Some(page::AudienceArg::Users)));
        assert!(Cli::try_parse_from(["golf", "setup", "--confirmed-by-user"]).is_err());
        assert!(Cli::try_parse_from(["golf", "setup", "--slug", "abc"]).is_err());
        assert!(Cli::try_parse_from(["golf", "setup", "--title", "My page"]).is_err());
    }

    #[test]
    fn scratch_and_report_remove_parse_without_an_output() {
        let named = Cli::try_parse_from(["golf", "analyse", "--scratch", "check"])
            .expect("named scratch analysis syntax");
        assert!(
            matches!(named.command, Command::Analyse(ModelFunction { entry: Some(name), scratch: true, .. }) if name == "check")
        );
        let cli = Cli::try_parse_from([
            "golf",
            "analyse",
            "--scratch",
            "src/probe.py:analyse",
            "--model",
            "build/arm",
        ])
        .expect("scratch analysis syntax");
        assert!(matches!(
            cli.command,
            Command::Analyse(ModelFunction { scratch: true, .. })
        ));
        assert!(
            Cli::try_parse_from([
                "golf",
                "analyse",
                "--scratch",
                "src/probe.py:analyse",
                "--out",
                "build/probe",
            ])
            .is_err()
        );
        let cli = Cli::try_parse_from(["golf", "report", "remove", "check"])
            .expect("report removal syntax");
        assert!(
            matches!(cli.command, Command::Report { action: ReportCommand::Remove { name } } if name == "check")
        );
        assert!(Cli::try_parse_from(["golf", "report", "list"]).is_ok());
        assert!(Cli::try_parse_from(["golf", "report", "list", "check"]).is_err());
        assert!(Cli::try_parse_from(["golf", "report", "remove"]).is_err());
        assert!(Cli::try_parse_from(["golf", "report", "delete", "check"]).is_err());
    }

    #[test]
    fn analyze_is_the_same_command_as_analyse() {
        for name in ["analyse", "analyze"] {
            let cli = Cli::try_parse_from([
                "golf",
                name,
                "stand.visibility:analyse",
                "--model",
                "build/stand",
            ])
            .expect(name);
            let Command::Analyse(function) = cli.command else {
                panic!("{name} is not analyse");
            };
            assert_eq!(
                (function.entry.as_deref(), function.models.as_slice()),
                (
                    Some("stand.visibility:analyse"),
                    ["build/stand".to_owned()].as_slice()
                ),
                "{name}"
            );
        }
    }

    #[test]
    fn page_commands_take_audience_and_folder() {
        assert!(matches!(
            Cli::try_parse_from(["golf", "page", "prepare", "--out", "page"])
                .expect("prepare options")
                .command,
            Command::Page {
                command: page::Command::Prepare { .. }
            }
        ));
        assert!(matches!(
            Cli::try_parse_from([
                "golf",
                "page",
                "record",
                "--url",
                "https://claude.ai/artifact/x",
                "--slug",
                "00000000-0000-4000-8000-0000000000aa",
                "--audience",
                "users",
                "--title",
                "Stand",
                "--confirmed-by-user",
            ])
            .expect("record options")
            .command,
            Command::Page {
                command: page::Command::Record {
                    slug: Some(_),
                    title: Some(_),
                    audience: page::AudienceArg::Users,
                    ..
                }
            }
        ));
        assert!(
            Cli::try_parse_from([
                "golf",
                "page",
                "record",
                "--url",
                "x",
                "--audience",
                "other"
            ])
            .is_err()
        );
        assert!(matches!(
            Cli::try_parse_from(["golf", "page", "send", "--full", "--reupload"])
                .expect("full send options")
                .command,
            Command::Page {
                command: page::Command::Send {
                    full: true,
                    reupload: true,
                    ..
                }
            }
        ));
        assert!(matches!(
            Cli::try_parse_from([
                "golf",
                "page",
                "deliver",
                "--pending",
                "abc123",
                "--uploaded",
                "-"
            ])
            .expect("deliver options")
            .command,
            Command::Page {
                command: page::Command::Deliver { .. }
            }
        ));
        assert!(
            Cli::try_parse_from(["golf", "live", "post", "findings", "--version", "2"]).is_err()
        );
        assert!(matches!(
            Cli::try_parse_from(["golf", "live", "post", "simulation", "--file", "run.json"])
                .expect("file post options")
                .command,
            Command::Live {
                command: Some(live::client::LiveCommand::Post { file: Some(_), .. }),
                ..
            }
        ));
        assert!(
            Cli::try_parse_from([
                "golf",
                "live",
                "post",
                "simulation",
                "--file",
                "run.json",
                "--clear"
            ])
            .is_err()
        );
        assert!(matches!(
            Cli::try_parse_from(["golf", "page", "status"])
                .expect("status options")
                .command,
            Command::Page {
                command: page::Command::Status
            }
        ));
        assert!(matches!(
            Cli::try_parse_from(["golf", "page", "files", "stand"])
                .expect("files options")
                .command,
            Command::Page {
                command: page::Command::Files { model: Some(_) }
            }
        ));
    }

    #[test]
    fn site_records_a_project_id_only_with_its_name() {
        let parse = |args: &[&str]| Cli::try_parse_from(["golf", "site"].iter().chain(args));
        assert!(matches!(
            parse(&[]).map(|c| c.command),
            Ok(Command::Site(_))
        ));
        assert!(parse(&["--record", "appgprj_1", "--name", "golf-a"]).is_ok());
        assert!(parse(&["--record", "appgprj_1", "--name", "golf-a", "--replace"]).is_ok());
        assert!(parse(&["--record", "appgprj_1"]).is_err());
        assert!(parse(&["--replace"]).is_err());
        assert!(parse(&["--forget"]).is_ok());
        assert!(parse(&["--forget", "--record", "appgprj_1", "--name", "golf-a"]).is_err());
    }

    #[test]
    fn features_accepts_a_part_and_optional_artifact() {
        let cli = Cli::try_parse_from(["golf", "features", "plate", "--model", "build/stand"])
            .expect("features options parse");
        assert_eq!(
            tool(cli.command, Path::new(".")).expect("features tool arguments"),
            ("features", json!({"part": "plate"}))
        );
        let cli = Cli::try_parse_from(["golf", "features", "plate"])
            .expect("features default version parses");
        assert_eq!(
            without_nulls(
                tool(cli.command, Path::new("."))
                    .expect("features tool arguments")
                    .1
            ),
            json!({"part": "plate"})
        );
    }

    #[test]
    fn render_accepts_repeated_feature_references() {
        let cli = Cli::try_parse_from([
            "golf",
            "render",
            "--show-feature",
            "brian:Wall(10v12)",
            "--show-feature",
            "brian:Hole(2v12)",
        ])
        .expect("feature options parse");
        assert_eq!(
            tool(cli.command, Path::new("."))
                .expect("render tool arguments")
                .1["show_features"],
            json!([{"part": "brian", "id": "Wall(10v12)"}, {"part": "brian", "id": "Hole(2v12)"}])
        );
        assert!(Cli::try_parse_from(["golf", "render", "--show-feature", "Wall(10v12)"]).is_err());
    }

    #[test]
    fn render_accepts_repeated_section_planes_and_a_ghost() {
        let cli = Cli::try_parse_from([
            "golf",
            "render",
            "--section",
            "-1,0,0,-2",
            "--section",
            "0,1,0,0",
            "--section-ghost",
        ])
        .expect("section options parse");
        let (name, args) =
            tool(cli.command, std::path::Path::new(".")).expect("render arguments convert");
        assert_eq!(name, "render");
        assert_eq!(
            args["section"],
            json!([[-1., 0., 0., -2.], [0., 1., 0., 0.]])
        );
        assert_eq!(args["section_ghost"], true);
    }
}
