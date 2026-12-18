/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! `golf setup`: checks session capabilities on request and prepares page helpers. Each page
//! qualification step gives the agent its next action.
//!
//! Check results are kept in the user cache, or in `.golf/setup/` when the cache is not
//! writable. The project keeps its diagnostic record in `.golf/setup/record.json`.

use std::collections::BTreeMap;
use std::fs;
use std::io;
use std::path::Path;
use std::path::PathBuf;
use std::time::Duration;

use base64::Engine;
use golf_guidance::Profile;
use serde::Deserialize;
use serde::Serialize;
use serde_json::Value;
use serde_json::json;
use sha2::Digest;
use sha2::Sha256;

use crate::guidance;
use crate::live::claude;
use crate::live::client::Page;
use crate::live::harness;
use crate::live::harness::Env;
use crate::live::harness::Harness;
use crate::page;
use crate::project::ChatgptSite;
use crate::project::InstalledSkills;
use crate::project::Project;
use crate::project::SetupRecord;
use crate::site;

/// The harnesses setup knows: the first three golf finds from its environment, and remote Claude
/// can also be selected explicitly.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Kind {
    ClaudeCode,
    ClaudeRemote,
    Codex,
    OpenaiChat,
    Other,
}

impl Kind {
    const ALL: [Self; 5] = [
        Self::ClaudeCode,
        Self::ClaudeRemote,
        Self::Codex,
        Self::OpenaiChat,
        Self::Other,
    ];

    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::ClaudeCode => "claude-code",
            Self::ClaudeRemote => "claude-remote",
            Self::Codex => "codex",
            Self::OpenaiChat => "openai-chat",
            Self::Other => "other",
        }
    }

    fn detected(env: Env) -> Option<Self> {
        let set = |name: &str| env(name).is_some_and(|value| !value.is_empty());
        if set("CODEX_THREAD_ID") && Harness::claude_marker(env) {
            return None;
        }
        match Harness::detect(env) {
            Harness::ClaudeCode => Some(Self::ClaudeCode),
            Harness::ClaudeRemote => Some(Self::ClaudeRemote),
            Harness::Codex => Some(Self::Codex),
            Harness::Unknown => None,
        }
    }

    /// The variable that shows a harness golf finds.
    fn variable(self) -> Option<&'static str> {
        match self {
            Self::ClaudeCode => Some("CLAUDE_CODE_SESSION_ID"),
            Self::ClaudeRemote => Some("CLAUDE_CODE_REMOTE"),
            Self::Codex => Some("CODEX_THREAD_ID"),
            _ => None,
        }
    }

    fn is_claude(self) -> bool {
        matches!(self, Self::ClaudeCode | Self::ClaudeRemote)
    }

    /// Whether the live page is offered: an agent on the user's computer that the page can wake.
    fn has_live(self) -> bool {
        matches!(self, Self::ClaudeCode | Self::Codex)
    }

    fn live_profile(self) -> Profile {
        match self {
            Self::Codex => Profile::CodexLive,
            _ => Profile::ClaudeLive,
        }
    }

    /// `None` where golf has no steps for the harness's way to publish a page.
    fn artifact_profile(self) -> Option<Profile> {
        match self {
            Self::ClaudeCode | Self::ClaudeRemote => Some(Profile::ClaudeArtifact),
            Self::Codex => Some(Profile::CodexArtifact),
            Self::OpenaiChat | Self::Other => None,
        }
    }

    fn setup_command(self) -> String {
        match self {
            Self::ClaudeRemote => "golf setup --harness claude-remote".to_owned(),
            _ if self.variable().is_some() => "golf setup".to_owned(),
            _ => format!("golf setup --harness {}", self.name()),
        }
    }
}

/// What the agent gives `golf setup`.
#[derive(Clone, Default, clap::Args)]
#[command(args_conflicts_with_subcommands = true)]
pub(crate) struct Args {
    #[command(subcommand)]
    command: Option<SetupCommand>,
    /// The agent harness when golf cannot determine it from the environment.
    #[arg(long)]
    harness: Option<String>,
    /// Confirm --harness when it conflicts with a clear environment marker.
    #[arg(long, requires = "harness")]
    harness_over_env: bool,
    /// Run diagnostics with no value, or report a check's result: artifact=TEXT for a Codex Site
    /// check readback; artifact=failed; live=failed when the live page did not load or its test
    /// event did not arrive; or live=remote for a Codex remote workspace.
    #[arg(long = "check", num_args = 0..=1, default_missing_value = "diagnostic")]
    checks: Vec<String>,
    /// Headless JSON diagnostic: {"complete": bool, "summary": string, "diagnostic": {"run": "passed"|"failed"}, "page": false}; failures also include "error".
    /// Runs no page qualification, publication or hooks.
    #[arg(long, requires = "checks", conflicts_with = "page")]
    no_page: bool,
    /// Runs every step and check again, and forgets the results the agent reported.
    #[arg(long)]
    redo: bool,
    /// The session's artifact page; an alias of `golf page record`.
    #[arg(long)]
    pub(crate) page: Option<String>,
    /// The artifact's slug UUID (optional; without it golf uses the URL).
    #[arg(long, requires = "page")]
    pub(crate) slug: Option<String>,
    /// Who can view the recorded artifact page.
    #[arg(long, value_enum, requires = "page")]
    pub(crate) audience: Option<page::AudienceArg>,
    /// The artifact's title (required for a public page).
    #[arg(long, requires = "page")]
    pub(crate) title: Option<String>,
    /// Confirm that the user approved a shared audience.
    #[arg(long, requires = "page")]
    pub(crate) confirmed_by_user: bool,
    /// Confirm that the user approved replacing another session's page.
    #[arg(long, requires = "page")]
    pub(crate) replace_other_session: bool,
    /// Legacy option; setup no longer installs project skills.
    #[arg(long, conflicts_with = "replace")]
    add: bool,
    /// Legacy option; setup retires golf-owned project skill sets automatically.
    #[arg(long)]
    replace: bool,
    /// full (PyPI), beta or `branch-<name>` (GitHub). If omitted, reuse the project's channel,
    /// else full. The design-once entry skill passes the channel chosen for this invocation.
    #[arg(long)]
    channel: Option<String>,
}

#[derive(Clone, Debug, clap::Subcommand)]
enum SetupCommand {
    /// Writes a page that tries each thing golf's pages need from a host (separate scripts,
    /// modules, text and binary files, the worker, WebAssembly, a database) and shows one row
    /// for each. For when a page does not load, or the host is one golf does not know. Setup's
    /// results do not change.
    Diagnose,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Outcome {
    Passed,
    Failed,
    /// golf could not finish the check, as when a lookup failed: the session may have the feature.
    Unchecked,
    /// The live page's prerequisites passed; the first `golf live open` confirms it.
    Candidate,
    Confirmed,
    /// The artifact route awaits a recorded stage or a Codex Site check result.
    Waiting,
}

/// The result of one check.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Check {
    result: Outcome,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    reason: Option<String>,
    /// What the user should know about a check that passed, such as a Codex version golf was not
    /// tested with.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    advisory: Option<String>,
    /// What the check read on the way, by name, such as Claude Code's version and where golf read
    /// its binary from.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    found: BTreeMap<String, String>,
    /// The agent reported it, so a new session keeps it, as it keeps a demonstration, until
    /// `--redo`.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    reported: bool,
    /// The token in the Codex Site check page's script, which what the host returned must hold.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    expected: Option<String>,
    /// Reports for this page that did not hold the token.
    #[serde(default, skip_serializing_if = "is_zero")]
    tries: u32,
}

fn is_zero(n: &u32) -> bool {
    *n == 0
}

impl Check {
    fn new(result: Outcome, reason: Option<String>) -> Self {
        Self {
            result,
            reason,
            advisory: None,
            found: BTreeMap::new(),
            reported: false,
            expected: None,
            tries: 0,
        }
    }

    fn reported(result: Outcome, reason: &str) -> Self {
        Self {
            reported: true,
            ..Self::new(result, Some(reason.to_owned()))
        }
    }
}

/// What setup knows of one harness in one project on this machine.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
struct State {
    harness: String,
    /// The session the checks ran in.
    session: Option<String>,
    golf: String,
    /// The environment values the checks came from.
    env: BTreeMap<String, String>,
    checks: BTreeMap<String, Check>,
    profile: Option<String>,
    /// The profile whose set this setup last wrote into the skills folder.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    wrote: Option<String>,
    complete: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    hosted_feed: Option<HostedFeed>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct HostedFeed {
    #[serde(default)]
    generation: Option<String>,
    site: ChatgptSite,
    result: String,
}

impl State {
    fn snapshot_site(&self) -> Option<&str> {
        self.checks
            .get("artifact")?
            .found
            .get(SNAPSHOT_SITE)
            .map(String::as_str)
    }

    fn check(&self, name: &str) -> Option<Outcome> {
        self.checks.get(name).map(|check| check.result)
    }

    fn profile(&self) -> Option<Profile> {
        self.profile.as_deref()?.parse().ok()
    }
}

/// The variables that decide whether the live page can work. A change in any of them, as a change
/// of session, makes setup run its probes again.
const PROBED: [&str; 6] = [
    "CLAUDE_CODE_ENTRYPOINT",
    "CLAUDE_CODE_SESSION_ORIGIN",
    "CLAUDE_CODE_REMOTE",
    "CLAUDE_CODE_EXECPATH",
    "CODEX_HOME",
    "SSH_CONNECTION",
];

/// The probed variables as setup records them: `SSH_CONNECTION` only as set, since its value
/// changes with each connection.
fn probed_env(env: Env) -> BTreeMap<String, String> {
    PROBED
        .iter()
        .filter_map(|name| {
            let value = env(name)?;
            let value = match *name {
                "SSH_CONNECTION" => "set".to_owned(),
                _ => value,
            };
            Some(((*name).to_owned(), value))
        })
        .collect()
}

/// Printed with every list of checks.
const RULES: [&str; 2] = [
    "A tool's name, a hook in the docs, an installed CLI or a product name is not evidence: golf \
     accepts only what it measures or a result it can verify.",
    "A check not done is a failed check.",
];

/// The volume of the part the run check makes, in mm³, which the diagnose page computes.
const CHECK_VOLUME: u64 = 24;
/// The exit status of [`CHECK_SCRIPT`] where it may not write its folder.
pub(crate) const STORAGE_EXIT: i32 = 3;

const CHECK_SCRIPT: &str = r#"from pathlib import Path
import sys

from golf_py import Assembly, Part, export_transfer
from golf_live_worker.artifact import ModelArtifact, save_model

STORAGE_EXIT = 3


def build():
    return Part.cuboid(2, 3, 4)


folder = Path(__file__).parent / "build/check"
try:
    save_model(folder, build(), {"command": "golf setup --check"})
except PermissionError as error:
    # A folder this process may not write, as in a sandbox: setup tries another.
    print(error, file=sys.stderr)
    sys.exit(STORAGE_EXIT)
artifact = ModelArtifact(folder)
part = artifact.load()
if abs(part.volume() - 24) > 1e-9:
    raise ValueError("The saved check part has the wrong volume")
assembly = Assembly("check")
assembly.place(part)
sys.stdout.buffer.write(export_transfer(assembly, preserve_ids=True))
"#;

/// The diagnose page's code is `(seed + volume * CODE_FACTOR) % CODE_RANGE`, six digits; the page
/// computes it the same way.
const CODE_FACTOR: u64 = 7919;
const CODE_RANGE: u64 = 1_000_000;

/// The reports the agent may give for one check page before the check fails.
const CHECK_TRIES: u32 = 3;

fn check_code(seed: u64, volume: u64) -> String {
    format!("{:06}", (seed + volume * CODE_FACTOR) % CODE_RANGE)
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// `{{script}}` is the name of the page's script.
const CHECK_PAGE: &str = include_str!("setup_check.html");

const DIAGNOSE_PAGE: &str = include_str!("setup_diagnose.html");
const DIAGNOSE_SCRIPT: &str = include_str!("setup_diagnose.js");

/// The reason of an artifact check failed by wrong reports.
const WRONG_REPORTS: &str = "what the agent reported did not show the check page's script";

/// The file in setup's cache folder where an earlier golf kept the one ChatGPT Site its checks
/// used on this computer, `golf-setup-check`. The checks go on each project's own Site now.
const OLD_SITE_FILE: &str = "sites-check.json";

/// What to tell the user where an earlier golf made its check Site on this computer: golf has
/// stopped using it and cannot delete it. `None` where there is no record of one.
fn old_check_site(cache: &Path) -> Option<String> {
    let record = fs::read(cache.join(OLD_SITE_FILE)).ok()?;
    let id = serde_json::from_slice::<Value>(&record)
        .ok()
        .and_then(|record| Some(format!(" (project_id {})", record["project_id"].as_str()?)))
        .unwrap_or_default();
    Some(format!(
        "An earlier golf made a private ChatGPT Site named golf-setup-check{id} for its checks. \
         golf no longer uses it: its check page now goes on each project's own Site. That Site \
         still exists in your ChatGPT account. I cannot delete it; you can, from your Sites."
    ))
}

/// Folders in `.golf/live`, and of the project's ChatGPT Site, where Codex publishes to one. The
/// Site's pages are beside them; the skill's `site.py` keeps folders of these names and leaves
/// them out of the Site's index.
const CHECK_FOLDER: &str = "setup-check";
const DIAGNOSE_FOLDER: &str = "setup-diagnose";

const DIAGNOSE_LINE: &str = "If you are unsure why a page failed, or the host is one golf does \
                             not know, run golf setup diagnose: it writes a page that shows, row \
                             by row, what the host can and cannot serve.";

/// The bytes of a project path's SHA-256 that name its folder of results.
const KEY_BYTES: usize = 8;

/// How long setup waits for the project's page server to say whether the wake is confirmed.
const STATUS_TIMEOUT: Duration = Duration::from_secs(5);

/// Said after a check of the run alone.
const FULL_CHECK: &str = "This checked only that golf runs. If the user wants to see the model in \
    3D, run golf setup --check, which finds the page this session can show.";

/// Said with the step that follows a failed live check in Codex.
const ASK_REMOTE: &str = "If you are Codex in ChatGPT (Cowork, also called Work Mode), where your \
    commands run on a remote workspace and not on the user's computer, run golf setup --check \
    live=remote now, and go on from what it prints.";

/// What to tell the user where golf could not finish the live page's checks for `reason`.
fn unchecked_live(reason: &str) -> String {
    format!(
        "I could not check whether the live page works in this session: {reason}. golf could not \
         finish that check, so this session may be able to have the live page."
    )
}

/// What to tell the user once when this session has no live page, from its live check where the
/// harness has one. A check golf could not finish is said as that, not as a session that lacks
/// what the page needs.
fn no_live_message(kind: Kind, live: Option<&Check>, windows: bool) -> String {
    let words = kind.words(windows);
    let from_here = table::live_from_here(kind, live, windows);
    let instead = "I'll carry on here and save the results for you to open, with surface \
                   references you can copy into the chat.";
    let reason = table::for_the_user(live)
        .or(live.and_then(|check| check.reason.as_deref()))
        .unwrap_or("its check failed");
    match live.map(|check| check.result) {
        Some(Outcome::Unchecked) => format!("{} {instead} {from_here}", unchecked_live(reason)),
        Some(_) => format!(
            "I can't connect the live page to this session: {reason}. {instead} {from_here}"
        ),
        None => format!(
            "This session has no live page. {} {instead} {from_here}",
            words.no_live
        ),
    }
}

/// The folder setup keeps its results in: `GOLF_SETUP_CACHE`, else the user's cache folder.
pub(crate) fn cache_folder(env: Env) -> Option<PathBuf> {
    let given = |name: &str| env(name).filter(|v| !v.is_empty()).map(PathBuf::from);
    given("GOLF_SETUP_CACHE").or_else(|| {
        let base = match cfg!(windows) {
            true => given("LOCALAPPDATA")?,
            false => given("XDG_CACHE_HOME").or_else(|| given("HOME").map(|h| h.join(".cache")))?,
        };
        Some(base.join("golf").join("setup"))
    })
}

/// The folder of `root`'s results in `cache`: a hash of its path, so no project's name shows.
fn project_folder(cache: &Path, root: &Path) -> PathBuf {
    let digest = Sha256::digest(root.to_string_lossy().as_bytes());
    cache.join(hex(&digest[..KEY_BYTES]))
}

#[cfg(test)]
fn state_file(cache: &Path, root: &Path, kind: Kind) -> PathBuf {
    project_folder(cache, root).join(format!("{}.json", kind.name()))
}

fn local_setup(root: &Path) -> PathBuf {
    root.join(".golf/setup")
}

/// This project's saved setup for `kind`: the project's own folder first, then the user cache.
fn saved_state(root: &Path, cache: Option<&Path>, kind: Kind) -> Option<State> {
    let name = format!("{}.json", kind.name());
    load(&local_setup(root).join(&name))
        .or_else(|| cache.and_then(|cache| load(&project_folder(cache, root).join(&name))))
        .filter(|state| state.harness == kind.name())
}

fn writable(folder: &Path) -> io::Result<()> {
    fs::create_dir_all(folder)?;
    let path = folder.join(format!(".write-check-{}", random()));
    fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&path)?;
    fs::remove_file(path)
}

fn storage_folder(cache: &Path, root: &Path, kind: Option<Kind>) -> Result<PathBuf, Value> {
    let cached = project_folder(cache, root);
    match writable(&cached) {
        Ok(()) => Ok(cached),
        Err(cache_error) => {
            let local = local_setup(root);
            match writable(&local) {
                Ok(()) => Ok(local),
                Err(local_error) => Err(refused(format!(
                    "setup cannot write {}: {cache_error}; or {}: {local_error}. Run {} \
                     again outside the sandbox (Claude Code: dangerouslyDisableSandbox; Codex: \
                     an escalated command).",
                    cached.display(),
                    local.display(),
                    kind.map_or_else(|| "golf setup diagnose".to_owned(), Kind::setup_command)
                ))),
            }
        }
    }
}

fn load(file: &Path) -> Option<State> {
    serde_json::from_slice(&fs::read(file).ok()?).ok()
}

fn save(file: &Path, state: &State) -> io::Result<()> {
    if let Some(folder) = file.parent() {
        fs::create_dir_all(folder)?;
    }
    fs::write(file, serde_json::to_string_pretty(state)? + "\n")
}

#[derive(Debug, thiserror::Error)]
pub(crate) enum RunCheckError {
    /// The script did not run: golf cannot work here.
    #[error("{0}")]
    Failed(String),
    /// Setup cannot write its scratch project, as in a sandbox.
    #[error("setup cannot write {path}: {source}")]
    Storage { path: PathBuf, source: io::Error },
}

#[derive(Debug, thiserror::Error)]
pub(crate) enum LiveCheckError {
    /// Something the live page needs is missing, or one of its probes failed.
    #[error("{0}")]
    Missing(String),
    /// golf could not finish the check, as when it cannot read Claude Code's version or write the
    /// settings file: it does not know whether the session can have the live page.
    #[error("{0}")]
    Unchecked(String),
    /// A sandbox refused the wake route; command routes may still work.
    #[error("{0}")]
    Sandboxed(String),
    /// golf takes the session's commands to run on a machine the user's browser cannot reach:
    /// Codex's folder, given here, is not on this one.
    #[error("{}", harness::remote_workspace(.0))]
    Remote(PathBuf),
}

/// Runs the run check's script in a folder, and gives the transfer file of its part.
pub(crate) type RunProbe<'a> = &'a mut dyn FnMut(&Path) -> Result<Vec<u8>, RunCheckError>;

/// What the live page's checks give where they pass; `advisory` and `found` go into the check.
#[derive(Clone, Debug, Default)]
pub(crate) struct LiveFound {
    /// The settings file the hook was written to, where that changed it.
    pub settings: Option<PathBuf>,
    pub advisory: Option<String>,
    pub found: BTreeMap<String, String>,
}

/// The live page's checks for a harness.
pub(crate) type LiveProbe<'a> = &'a dyn Fn(Kind) -> Result<LiveFound, LiveCheckError>;

/// What setup works with, so tests can give a fake environment.
pub(crate) struct Setup<'a> {
    pub root: &'a Path,
    pub exe: &'a Path,
    pub env: Env<'a>,
    pub cache: PathBuf,
    /// `std::env::consts::OS` and `ARCH`.
    pub platform: (&'a str, &'a str),
    pub run_probe: RunProbe<'a>,
    /// The folder of the page runtime, for the diagnose page.
    pub runtime: Option<PathBuf>,
    /// Replaces Claude Code's and Codex's live checks.
    pub live_probe: Option<LiveProbe<'a>>,
}

fn supported(platform: (&str, &str)) -> bool {
    matches!(
        platform,
        ("linux", "x86_64") | ("macos", "aarch64") | ("windows", "x86_64")
    )
}

fn refused(error: impl Into<String>) -> Value {
    json!({"complete": false, "error": error.into()})
}

/// The harness from the environment and the agent's answer, or the reply that asks or refuses.
fn resolve(env: Env, given: Option<&str>, harness_over_env: bool) -> Result<Kind, Value> {
    let named = given
        .map(|name| {
            Kind::ALL
                .into_iter()
                .find(|kind| kind.name() == name)
                .ok_or_else(|| {
                    refused(format!(
                        "there is no harness {name:?}; the harnesses are {:?}",
                        Kind::ALL.map(Kind::name)
                    ))
                })
        })
        .transpose()?;
    match (Kind::detected(env), named) {
        (Some(kind), None) => Ok(kind),
        (Some(kind), Some(named)) if named == kind => Ok(kind),
        (Some(_), Some(named)) if harness_over_env => Ok(named),
        (Some(kind), Some(named)) => {
            let marker = match kind {
                Kind::ClaudeRemote if env("CLAUDE_CODE_REMOTE").as_deref() != Some("true") => {
                    if env("CLAUDE_CODE_ENTRYPOINT").as_deref() == Some("remote_cowork") {
                        "CLAUDE_CODE_ENTRYPOINT=remote_cowork"
                    } else {
                        "CLAUDE_CODE_SESSION_ORIGIN=claude_ai_chat"
                    }
                }
                _ => kind.variable().unwrap_or_default(),
            };
            Err(refused(format!(
                "environment identifies {} ({}); --harness {} conflicts. If this is intentional, \
                 repeat --harness {} with --harness-over-env",
                kind.name(),
                marker,
                named.name(),
                named.name()
            )))
        }
        (None, Some(Kind::ClaudeCode))
            if !harness_over_env
                && Harness::remote_marker(env)
                && env("CLAUDE_CODE_REMOTE")
                    .is_none_or(|value| value.is_empty() || value == "true") =>
        {
            Err(refused(
                "the Claude remote markers identify remote Claude, even though a Codex marker \
                 makes this session ambiguous; --harness claude-code conflicts. Repeat \
                 --harness claude-code with --harness-over-env if this is intentional",
            ))
        }
        (None, Some(named)) => Ok(named),
        (None, None) => {
            let reason = if Harness::claude_marker(env)
                && env("CODEX_THREAD_ID").is_some_and(|value| !value.is_empty())
            {
                let claude = [
                    "CLAUDE_CODE_REMOTE",
                    "CLAUDE_CODE_ENTRYPOINT",
                    "CLAUDE_CODE_SESSION_ORIGIN",
                    "CLAUDE_CODE_SESSION_ID",
                ]
                .into_iter()
                .filter(|name| match *name {
                    "CLAUDE_CODE_REMOTE" => env(name).as_deref() == Some("true"),
                    "CLAUDE_CODE_ENTRYPOINT" => env(name).as_deref() == Some("remote_cowork"),
                    "CLAUDE_CODE_SESSION_ORIGIN" => env(name).as_deref() == Some("claude_ai_chat"),
                    _ => env(name).is_some_and(|value| !value.is_empty()),
                })
                .collect::<Vec<_>>()
                .join(", ");
                format!(
                    "both Claude ({claude}) and Codex (CODEX_THREAD_ID) session markers are present"
                )
            } else if env("CLAUDE_CODE_REMOTE")
                .is_some_and(|value| !value.is_empty() && value != "true")
            {
                "CLAUDE_CODE_REMOTE has an unexpected value".to_owned()
            } else {
                "golf cannot tell from its environment which agent runs it".to_owned()
            };
            Err(json!({"complete": false, "step": "harness",
                "next": format!("{reason}; run golf setup again with --harness \
                    claude-remote|claude-code|codex|openai-chat|other")}))
        }
    }
}

fn session(kind: Kind, env: Env) -> Option<String> {
    match kind {
        Kind::ClaudeCode | Kind::ClaudeRemote => env("CLAUDE_CODE_SESSION_ID"),
        Kind::Codex => env("CODEX_THREAD_ID"),
        _ => None,
    }
}

/// A page needs TCP, but command reporting can use the shared folder without it.
fn command_route(root: &Path) -> Result<&'static str, LiveCheckError> {
    if std::net::TcpListener::bind(("127.0.0.1", 0)).is_ok() {
        return Ok("unknown");
    }
    crate::live::queue::prepare(&crate::project::Project::new(root).out())
        .map(|()| "unavailable")
        .map_err(|e| {
            LiveCheckError::Unchecked(format!(
                "no TCP listener or file queue for live commands: {e}"
            ))
        })
}

/// The live page's checks for Claude Code, then the hook and its dry run.
fn claude_live(root: &Path, exe: &Path, env: Env) -> Result<LiveFound, LiveCheckError> {
    if let Some(reason) = harness::unattended(env) {
        return Err(LiveCheckError::Missing(reason));
    }
    let version = claude::supported_version(env).map_err(|e| match e {
        claude::VersionError::Older(_) => LiveCheckError::Missing(e.to_string()),
        claude::VersionError::Unread(_) => LiveCheckError::Unchecked(e.to_string()),
    })?;
    let started = claude::started_in(env);
    let settings_root = started.clone().unwrap_or_else(|| root.to_owned());
    let settings = claude::settings_file(&settings_root);
    claude::writable(&settings_root).map_err(|e| {
        LiveCheckError::Unchecked(format!("cannot write {}: {e}", settings.display()))
    })?;
    let page_access = command_route(root)?;
    let changed = claude::install(&settings_root, exe, root).map_err(|e| {
        LiveCheckError::Unchecked(format!("writing the hook to {}: {e}", settings.display()))
    })?;
    let session = env("CLAUDE_CODE_SESSION_ID").unwrap_or_default();
    let ran = claude::dry_run(root, exe, &format!("setup-{session}"));
    if ran.as_ref().is_ok_and(|code| *code == 0) {
        return Ok(LiveFound {
            settings: changed.then_some(settings),
            advisory: harness::other_project(root, env),
            found: [
                Some((
                    "hook_settings",
                    claude::settings_file(&settings_root).display().to_string(),
                )),
                Some(("page_access", page_access.to_owned())),
                Some(("claude_code_version", version.number)),
                Some(("claude_code_binary_from", version.binary_from.to_owned())),
                started.map(|started| (claude::STARTED_IN, started.display().to_string())),
            ]
            .into_iter()
            .flatten()
            .map(|(name, value)| (name.to_owned(), value))
            .collect(),
        });
    }
    // A hook that does not work is not left behind.
    let _ = claude::remove(&settings_root, root);
    Err(match ran {
        Ok(code) => LiveCheckError::Missing(format!(
            "the hook exited {code} for a session with no page; it must exit 0"
        )),
        Err(e) => LiveCheckError::Unchecked(format!("running the hook: {e}")),
    })
}

/// The live page's checks for Codex: listening, then the route to this thread. A Codex version
/// golf was not tested with is an advisory, not a failure: the route's probe decides.
fn codex_live(root: &Path, env: Env) -> Result<LiveFound, LiveCheckError> {
    let page_access = command_route(root)?;
    if let Some(folder) = harness::codex_elsewhere(env) {
        return Err(LiveCheckError::Remote(folder));
    }
    match harness::codex_route(env) {
        Ok(route) => Ok(LiveFound {
            settings: None,
            advisory: route
                .untested()
                .map(|untested| format!("{untested}; the live page passed its checks here.")),
            found: [
                Some(("page_access".to_owned(), page_access.to_owned())),
                Some(("route".to_owned(), route.name().to_owned())),
                route
                    .version
                    .map(|version| ("codex_version".to_owned(), version)),
            ]
            .into_iter()
            .flatten()
            .collect(),
        }),
        Err(e) if e.kind() == io::ErrorKind::PermissionDenied => {
            Err(LiveCheckError::Sandboxed(format!(
                "wake unavailable ({e}); live commands can still use a file queue where they run"
            )))
        }
        Err(e) => Err(LiveCheckError::Missing(e.to_string())),
    }
}

/// What the agent is told about the live page in this environment.
fn live_notes(
    root: &Path,
    kind: Kind,
    env: Env,
    platform: (&str, &str),
    started: Option<&Path>,
) -> Vec<String> {
    let mut notes = Vec::new();
    match kind {
        Kind::ClaudeCode | Kind::Codex => notes.push(
            "If using the local live page, run golf live open where commands run and read golf live status for command routes, page access and wake separately. If the user's browser cannot reach the page, repair the stage route or use a renderer stage the user's browser can reach; do not change security settings to make it reachable."
                .to_owned(),
        ),
        _ => return notes,
    }
    if let Some(reason) = harness::access_reason(env) {
        notes.push(format!(
            "{reason}: the user's browser may not reach http://127.0.0.1 here. If the page does not load for them, run golf setup --check live=failed."
        ));
    }
    if kind != Kind::ClaudeCode {
        return notes;
    }
    if platform.0 == "windows" {
        notes.push(claude::WINDOWS_SANDBOX.to_owned());
    }
    match started {
        None => notes.push(claude::FOLDER_UNREAD.to_owned()),
        Some(started) if !root.starts_with(started) => notes.push(format!(
            "Claude Code started in {}, outside this golf project. golf wrote this project's Stop hook into {} because Claude Code reads hooks from its start folder. The hook acts only for this golf project.",
            started.display(), claude::settings_file(started).display()
        )),
        Some(_) => {}
    }
    notes
}

/// Whether the project's page server has confirmed the wake for `session` in this run of it.
fn confirmed(root: &Path, kind: Kind, session: &str) -> bool {
    let Some(page) = Page::find(root) else {
        return false;
    };
    let harness = match kind {
        Kind::Codex => Harness::Codex,
        _ => Harness::ClaudeCode,
    };
    let status =
        json!({"request": "status", "session": {"harness": harness.name(), "id": session}});
    page.request(&status, STATUS_TIMEOUT)
        .is_ok_and(|reply| reply["agent"]["confirmed"] == true)
}

/// The publish action for the page setup wrote into `.golf/live/<folder>/`: the page, every other
/// file in the folder as a supporting file, and `capabilities`. A transfer file goes with a type
/// Claude's artifacts serve, as `fetch` does not read the type.
fn publish_action(root: &Path, folder: &str, capabilities: Value) -> Option<Value> {
    let folder = Project::new(root).out().join(folder);
    let entry = folder.join("index.html");
    if !entry.is_file() {
        return None;
    }
    let files = golf_guidance::files_in(&folder)
        .ok()?
        .into_iter()
        .filter(|name| name != "index.html")
        .map(|name| {
            let path = folder.join(&name);
            let source = match name.ends_with(".golf-transfer") {
                true => json!({"from": path, "contentType": "application/wasm"}),
                false => json!(path),
            };
            (name, source)
        })
        .collect::<serde_json::Map<_, _>>();
    let mut publish = json!({"entry": entry, "files": files});
    if capabilities.as_object().is_some_and(|c| !c.is_empty()) {
        publish["capabilities"] = capabilities;
    }
    Some(publish)
}

pub(crate) fn is_generated_check(bytes: &[u8]) -> bool {
    let Some(script) = std::str::from_utf8(bytes)
        .ok()
        .and_then(|html| {
            html.split_once("<script src=\"")
                .and_then(|(_, rest)| rest.split_once('"'))
        })
        .map(|(name, _)| name)
    else {
        return false;
    };
    script
        .strip_prefix("check-")
        .and_then(|s| s.strip_suffix(".js"))
        .is_some_and(is_token)
        && CHECK_PAGE.replace("{{script}}", script).as_bytes() == bytes
}

fn check_script(token: &str) -> String {
    format!("check-{token}.js")
}

fn check_script_text(token: &str) -> String {
    format!("window.GOLF_SETUP_CHECK = {{\"token\": \"{token}\"}};\n")
}

/// Whether what the host returned shows the check page's script as a separate file: its text,
/// or a listing line with its name and size. Quotes and white space do not count, as shells and
/// hosts change them. The name alone is not enough, since `index.html` names the script and a
/// host's sign-in or error page may repeat the address asked for.
fn shows_script(returned: &str, token: &str) -> bool {
    let bare = |text: &str| {
        text.chars()
            .filter(|c| !c.is_whitespace() && !matches!(c, '"' | '\'' | '\\'))
            .collect::<String>()
    };
    let size = check_script_text(token).len().to_string();
    bare(returned).contains(&bare(&check_script_text(token)))
        || returned.lines().any(|line| {
            let words = line.split_whitespace().collect::<Vec<_>>();
            line.contains(&check_script(token))
                && words
                    .windows(2)
                    .any(|pair| pair == [size.as_str(), "bytes"])
        })
}

/// Whether a report is a page, as when the agent folded the script into it and read the page.
fn is_page(returned: &str) -> bool {
    let lower = returned.to_ascii_lowercase();
    ["<script", "<html", "<!doctype"]
        .iter()
        .any(|tag| lower.contains(tag))
}

/// Whether `check` waits for a report on a page this golf wrote and that is still there.
fn page_waits(root: &Path, check: &Check) -> bool {
    check.result == Outcome::Waiting
        && check.expected.as_deref().is_some_and(|token| {
            is_token(token)
                && Project::new(root)
                    .out()
                    .join(CHECK_FOLDER)
                    .join(check_script(token))
                    .is_file()
        })
}

/// Gives the publish action.
fn write_check_page(root: &Path, token: &str) -> io::Result<Value> {
    let folder = Project::new(root).out().join(CHECK_FOLDER);
    let _ = fs::remove_dir_all(&folder);
    fs::create_dir_all(&folder)?;
    let script = check_script(token);
    fs::write(
        folder.join("index.html"),
        CHECK_PAGE.replace("{{script}}", &script),
    )?;
    fs::write(folder.join(&script), check_script_text(token))?;
    publish_action(root, CHECK_FOLDER, json!({}))
        .ok_or_else(|| io::Error::other("the check page was not written"))
}

/// FNV-1a over 32 bits, as the diagnose page computes it.
fn fnv1a(bytes: &[u8]) -> u32 {
    bytes.iter().fold(0x811c_9dc5, |hash: u32, byte| {
        (hash ^ u32::from(*byte)).wrapping_mul(0x0100_0193)
    })
}

fn diagnose_data(transfer: &[u8], seed: u64, code: &str) -> String {
    let data = json!({
        "seed": seed, "code": code,
        "transfer": {"bytes": transfer.len(), "fnv": format!("{:08x}", fnv1a(transfer))},
    });
    format!("window.GOLF_SETUP_DIAGNOSE = {data};\n")
}

pub(crate) fn is_generated_diagnose(data: &[u8], transfer: &[u8]) -> bool {
    let Some(seed) = std::str::from_utf8(data)
        .ok()
        .and_then(|s| {
            s.strip_prefix("window.GOLF_SETUP_DIAGNOSE = ")?
                .strip_suffix(";\n")
        })
        .and_then(|json| serde_json::from_str::<Value>(json).ok())
        .and_then(|value| value["seed"].as_u64())
        .filter(|seed| *seed < CODE_RANGE)
    else {
        return false;
    };
    diagnose_data(transfer, seed, &check_code(seed, CHECK_VOLUME)).as_bytes() == data
}

/// Gives the code the page shows and the publish action.
fn write_diagnose_page(
    root: &Path,
    runtime: &Path,
    transfer: &[u8],
    seed: u64,
) -> io::Result<(String, Value)> {
    let folder = Project::new(root).out().join(DIAGNOSE_FOLDER);
    let _ = fs::remove_dir_all(&folder);
    fs::create_dir_all(&folder)?;
    fs::write(folder.join("index.html"), DIAGNOSE_PAGE)?;
    fs::write(folder.join("diagnose.js"), DIAGNOSE_SCRIPT)?;
    let code = check_code(seed, CHECK_VOLUME);
    fs::write(folder.join("data.js"), diagnose_data(transfer, seed, &code))?;
    fs::write(folder.join("model.golf-transfer"), transfer)?;
    let encoded = base64::engine::general_purpose::STANDARD.encode(transfer);
    fs::write(folder.join("model.golf-transfer.b64.txt"), encoded + "\n")?;
    for name in crate::live::runtime_file_names() {
        let from = runtime.join(name);
        fs::copy(&from, folder.join(name))
            .map_err(|e| io::Error::new(e.kind(), format!("copying {}: {e}", from.display())))?;
    }
    let publish = publish_action(root, DIAGNOSE_FOLDER, json!({"db": {}}))
        .ok_or_else(|| io::Error::other("the diagnose page was not written"))?;
    Ok((code, publish))
}

fn random() -> u64 {
    let mut bytes = [0; 8];
    crate::live::http::fill_random(&mut bytes);
    u64::from_be_bytes(bytes)
}

fn token() -> String {
    hex(&random().to_be_bytes())
}

fn is_token(text: &str) -> bool {
    text.len() == 16 && text.bytes().all(|b| b.is_ascii_hexdigit())
}

fn publish_steps(kind: Option<Kind>, publish: &Value, place: Option<&SitePlace>) -> String {
    match (kind, place) {
        (Some(kind), _) if kind.is_claude() => {
            let capabilities = match publish.get("capabilities") {
                Some(_) => ", \"capabilities\": <publish.capabilities>",
                None => "",
            };
            format!(
                "Publish publish.entry as index.html and each entry in publish.files as a \
                 supporting file at its key's path (the source is its value, or its from field). \
                 In Claude Code, for example: {{\"action\": \"publish\", \"file_path\": <publish.entry>, \
                 \"icon\": \"check\", \"files\": <publish.files>{capabilities}}}. In Cowork use \
                 publish_files with a list of {{as, path}} for index.html and each supporting \
                 file. Cowork declares capabilities separately."
            )
        }
        (_, Some(place)) => place.steps(),
        _ => "Use your host's tool for pages.".to_owned(),
    }
}

/// Where Codex publishes one of golf's own pages: a folder of the project's ChatGPT Site.
struct SitePlace {
    /// The Site recorded for the project.
    site: Option<ChatgptSite>,
    /// The suggested name for a new Site and whether it comes from a meaningful project name.
    suggested: site::SuggestedName,
    /// The page's folder in the Site, beside the project's pages.
    folder: &'static str,
    /// The command that gave the steps, to run again.
    command: &'static str,
    /// What the agent does where the page cannot go on a Site: the user does not want one, or the
    /// session has no Sites tools.
    without: &'static str,
}

impl SitePlace {
    fn check(root: &Path) -> Self {
        Self {
            site: site::recorded(root),
            suggested: site::suggest(&Project::new(root)),
            folder: CHECK_FOLDER,
            command: "golf setup",
            without: "stop publishing (do not create or deploy a Site), run golf setup --check artifact=failed, then report that page publishing failed. Continue CAD work and repair the renderer stage before showing visual results",
        }
    }

    fn diagnose(root: &Path) -> Self {
        Self {
            folder: DIAGNOSE_FOLDER,
            command: "golf setup diagnose",
            without: "tell the user the page is not published, and stop here",
            ..Self::check(root)
        }
    }

    fn ask(&self, reply: &mut Value) {
        if self.site.is_none() {
            reply["ask_user"] = json!(site::question(&self.suggested));
            reply["name_guidance"] = json!(site::name_guidance(&self.suggested));
        }
    }

    fn steps(&self) -> String {
        let Self {
            suggested,
            folder,
            command,
            without,
            ..
        } = self;
        let start = format!(
            "With ChatGPT Sites (the sites plugin): load its sites skill, and where these steps \
             differ from it, follow the skill. <plugin-root> is the plugin's folder, which the \
             skill names; run its helpers escalated where the sandbox blocks the network. If this \
             session has no Sites tools, {without}."
        );
        let init_flag = match *folder {
            CHECK_FOLDER => "--with-setup-check",
            DIAGNOSE_FOLDER => "--with-setup-diagnose",
            _ => "",
        };
        let scaffold = format!(
            "From this golf project folder, run `golf site init <checkout_path> {init_flag}`, \
             with `.` as the path where this folder is the Site's checkout. It \
             installs golf's live viewer at the Site root (`public/index.html` and \
             `public/viewer/`), configures the D1 (`DB`) and R2 (`BUCKET`) API routes for live \
             updates, preserves every existing sub-page and `public/pages.json`, and copies \
             `{folder}/` into `public/{folder}/` (or `dist/{folder}/` for a legacy static Site)."
        );
        let prepare_feed = if *folder == CHECK_FOLDER {
            " For a checkout with live API routes, prepare the feed before packaging. In the golf project, \
             keep one bash terminal open. Reuse this project's live process and its retained shell if available. \
             Otherwise run `set +x; set +o history; golf live open </dev/null &` there and wait for startup. \
             Run `printf '%s\\n' '{}' | golf live site-connect` in that shell. For a newly created key only: Set GOLF_WRITE_KEY_SHA256 \
             with update_environment_variables on the approved project_id, using the returned write_key_sha256 \
             as a secret. For write_key_source=reused, keep the deployed verifier. Reconnect without a key change or deployment. If the key needs recovery, tell the user before rotating it. Keep the same live process for hosted readback. If feed preparation fails, continue \
             with the viewer and its standalone JavaScript check, and report the feed issue separately."
        } else {
            ""
        };
        let deploy = "Call save_version_and_deploy_private with the project_id, commit_sha and \
                      archive the helper gives. Keep the returned version or deployment ID. If publication is \
                      pending, report that it is publishing and resume checks when the intended version is active. \
                      Then record the URL with \
                      `golf site --record <project_id> --name <the slug> --url <the Site's URL>`.";
        let name_step = site::name_guidance(suggested);
        match &self.site {
            Some(site) => format!(
                "{start} Deploy a new version to this project's Site, {} (project_id {id}), as \
                 the skill says for an existing Site. The page goes in the Site's {folder}/ \
                 folder, beside the live root viewer and the project's pages. (1) get_site with \
                 that project_id. If it says the Site is not found or deleted, run golf site \
                 --forget, then {command} again: it gives the steps for a new Site. On any other \
                 failure, stop and tell the user what get_site returned. Only if get_site shows \
                 that the Site has no version yet, do this in place of step 3: in a new empty \
                 folder outside the project, run `node <plugin-root>/scripts/project-setup.mjs` \
                 then `node <plugin-root>/scripts/set-project-id.mjs --project-id {id}` (omit \
                 --static-directory), use that folder as checkout_path, and leave source out of \
                 step 5. (2) create_source_repository_write_credential for it. (3) In a new empty \
                 folder outside the project, start `node <plugin-root>/scripts/site-workflow.mjs \
                 --project-id {id}` with a terminal; when it prints \"Ready for Site workflow JSON \
                 on stdin\", write one line: {{\"credential\": <the credential>}}. It opens the \
                 Site's source and gives checkout_path. If it fails, stop and tell the user: a \
                 deploy without the Site's source would remove the project's pages. (4) For a Site \
                 with an existing version, run `golf site setup-page <checkout_path> {folder}`. \
                 If a legacy setup file conflicts, preserve it in the Site source and ask the \
                 owner where to move it before running the command again. \
                 For a new checkout with no deployed version: {scaffold} \
                 Leave every other page folder and `public/pages.json` intact. Keep `.openai/`. \
                 If `package.json` is present and `node_modules` is missing, run `node \
                 <plugin-root>/scripts/install-dependencies.mjs` in checkout_path.{prepare_feed} (5) Start the \
                 helper the same way and write {{\"credential\": <the credential>, \"source\": \
                 <the result of step 3>, \"commands\": [[\"node\", \
                 \"<plugin-root>/scripts/build-site.mjs\"]], \"archivePath\": <an absolute path \
                 outside checkout_path>}} (or `\"commands\": []` only if this checkout is still a \
                 legacy static-only checkout without `package.json`). (6) {deploy}",
                site.name,
                id = site.project_id,
            ),
            None => format!(
                "{start} This project has no ChatGPT Site yet, and no tool can delete one. {name_step} For a new Site, ask \
                 the user for approval using ask_user with the checked name. If they say no, {without}. If \
                 they say yes: (1) create_site with `slug` and `title` set to the chosen slug and \
                 `creation_intent: \"user_requested\"` (omit `publish_on_push`): it makes a \
                 private, unpublished Site and gives its project_id and a source credential. If \
                 the slug is taken, do not add a number: ask the user whether that Site is this \
                 project's. If it is, find its project_id with list_sites (role: \"owner\") and \
                 get_site, run `golf site --record <project_id> --name <the slug>`, then \
                 {command} again. If it is not, or create_site refuses the slug for another \
                 reason, ask the user for another name and use it. Run `golf site --record \
                 <project_id> --name <the slug>` at once: this Site then holds the live viewer \
                 and every page of the project. (2) In a new empty folder outside the project, \
                 run `node <plugin-root>/scripts/project-setup.mjs`, then `node \
                 <plugin-root>/scripts/set-project-id.mjs --project-id <project_id>` (omit \
                 --static-directory). (3) {scaffold} Then run `node \
                 <plugin-root>/scripts/install-dependencies.mjs` in that folder if `node_modules` \
                 is missing.{prepare_feed} (4) Start `node <plugin-root>/scripts/site-workflow.mjs --project-id \
                 <project_id>` with a terminal; when it prints \"Ready for Site workflow JSON on \
                 stdin\", write one line: {{\"credential\": <the credential>, \"commands\": \
                 [[\"node\", \"<plugin-root>/scripts/build-site.mjs\"]], \"archivePath\": <an \
                 absolute path outside that folder>}}. (5) {deploy}"
            ),
        }
    }
}

fn read_back_steps(kind: Kind, script: &str) -> String {
    match kind {
        Kind::Codex => format!(
            "No Sites tool reads a deployed file, and without its owner's token the Site answers \
             401 with a sign-in page. get_site with the project_id gives the Site's \
             siwc_bypass_bearer_token. Give it to curl on its standard input, as the skill gives \
             the helper its credential: start stty -echo; curl --config - --silent --show-error \
             <the Site's URL>/{CHECK_FOLDER}/{script}; stty echo with a terminal, so the terminal \
             does not show the token (on Windows, curl.exe; Windows is untested here); write the \
             line header = \
             \"OAI-Sites-Authorization: Bearer <that token>\", then end the input (Ctrl-D; Ctrl-Z \
             and Enter on Windows). Keep the token out of command lines, files in the project, \
             what you tell the user and the report, and do not add -v, --include or --trace. curl \
             prints the file's text."
        ),
        _ => format!(
            "With the url the publish returned: {{\"action\": \"list\", \"scope\": \"files\", \
             \"url\": <url>}}, which lists the published files; or {{\"action\": \"read\", \
             \"url\": <url>, \"path\": \"{script}\"}}, which gives the file's text. read must \
             name the file by its published path, {script}, not index.html. In Cowork, use \
             list_files or read_file for that path."
        ),
    }
}

/// What the agent reports for the artifact check.
fn what_to_report(kind: Kind, script: &str) -> String {
    match kind {
        Kind::Codex => format!("the text of {script} as curl printed it"),
        _ => format!("the text of {script}, or the listing's line for it"),
    }
}

fn artifact_steps(kind: Kind, publish: &Value, script: &str, place: Option<&SitePlace>) -> String {
    let user = match place.is_some_and(|place| place.site.is_none()) {
        true => "You need the user only for the question in ask_user.",
        false => "You do not need the user for this.",
    };
    format!(
        "Publish {} as ONE page, with {script} as a separate supporting file at that name; do not \
         change or rename either file. {} Then read that supporting file back through the host. {} \
         Then run {command} --check 'artifact=<what the host returned>': {}. {user} If your tool \
         cannot publish a supporting file separately, or cannot read the page back, report \
         failed: run {command} --check artifact=failed. Do not fold the file into the page.",
        publish["entry"].as_str().unwrap_or("index.html"),
        publish_steps(Some(kind), publish, place),
        read_back_steps(kind, script),
        what_to_report(kind, script),
        command = kind.setup_command(),
    )
}

/// Applies the results the agent reports; gives the reply for one golf cannot take.
fn apply_reports(
    root: &Path,
    kind: Kind,
    state: &mut State,
    reports: &[String],
) -> Result<(), Value> {
    let command = kind.setup_command();
    for report in reports {
        match report.split_once('=') {
            Some(("artifact", returned))
                if kind.artifact_profile().is_some()
                    && returned.trim().eq_ignore_ascii_case("failed") =>
            {
                state.checks.insert(
                    "artifact".into(),
                    Check::reported(
                        Outcome::Failed,
                        "the agent could not publish or confirm the page in this session",
                    ),
                );
            }
            Some(("artifact", _)) if kind.is_claude() => {
                return Err(refused(
                    "The renderer stage is the artifact check. Run golf page prepare --out <dir>, publish the stage, declare capabilities, check its audience, then record its URL with golf page record --url <url> --slug <uuid> --audience private (or golf setup --page <url> --slug <uuid> --audience private). Act on the returned page.next and read the stage acknowledgement as its check.",
                ));
            }
            Some(("artifact", returned)) if kind.artifact_profile().is_some() => {
                let Some(check) = state
                    .checks
                    .get_mut("artifact")
                    .filter(|c| c.result == Outcome::Waiting)
                else {
                    return Err(refused(format!(
                        "no artifact check page waits for what the host returned; run {command} \
                         to see the step, or {command} --redo to start again"
                    )));
                };
                let token = check.expected.clone().unwrap_or_default();
                if check.found.contains_key(SNAPSHOT_SITE) {
                    if returned.trim() != token {
                        return Err(refused(
                            "The hosted catalog digest does not match this checkout. Check the active deployment and run golf setup --check again.",
                        ));
                    }
                    check.result = Outcome::Passed;
                    continue;
                }
                if is_page(returned) {
                    return Err(json!({"complete": false, "step": "artifact",
                        "error": format!(
                            "that is a page, not the script: report {}, read back by its \
                             published path. If your host cannot publish the script as a separate \
                             file, run {command} --check artifact=failed.",
                            what_to_report(kind, &check_script(&token)))}));
                }
                if shows_script(returned, &token) {
                    *check = Check::new(Outcome::Passed, None);
                } else {
                    check.tries += 1;
                    if check.tries >= CHECK_TRIES {
                        *check = Check::reported(Outcome::Failed, WRONG_REPORTS);
                    } else {
                        return Err(json!({"complete": false, "step": "artifact",
                            "error": format!(
                                "what you reported does not show {}: report {}, read back from \
                                 the published page ({} tries left), or run {command} --check \
                                 artifact=failed.",
                                check_script(&token),
                                what_to_report(kind, &check_script(&token)),
                                CHECK_TRIES - check.tries)}));
                    }
                }
            }
            Some(("site-feed", result @ ("verified" | "snapshot_only" | "unavailable")))
                if kind == Kind::Codex && state.profile() == Some(Profile::CodexArtifact) =>
            {
                let site = site::recorded(root)
                    .ok_or_else(|| refused("Record the project Site before reporting its feed."))?;
                let generation = crate::live::generation(&Project::new(root));
                if result == "verified" && generation.is_none() {
                    return Err(refused(
                        "Start the live process and verify the hosted activity first.",
                    ));
                }
                state.hosted_feed = Some(HostedFeed {
                    generation,
                    site,
                    result: result.to_owned(),
                });
            }
            Some(("live", "remote")) if kind == Kind::Codex => {
                state.checks.insert(
                    "live".into(),
                    Check {
                        found: BTreeMap::from([(
                            harness::REMOTE.to_owned(),
                            "the agent reported it".to_owned(),
                        )]),
                        ..Check::reported(
                            Outcome::Failed,
                            "the agent reported that this Codex session runs its commands on a \
                             remote workspace, as ChatGPT Cowork does, where the user's browser \
                             cannot reach the live page",
                        )
                    },
                );
            }
            Some(("live", "failed")) if kind.has_live() => {
                state.checks.insert(
                    "live".into(),
                    Check::reported(
                        Outcome::Failed,
                        "the live page did not load, or its test event did not come",
                    ),
                );
            }
            _ => {
                return Err(refused(format!(
                    "{report:?} is not a check result {} takes; give artifact=<what the host \
                     returned>, artifact=failed, live=failed or (Codex) live=remote as the harness \
                     has them",
                    kind.name()
                )));
            }
        }
        state.complete = false;
    }
    Ok(())
}

/// The channel to record: the one given, else the project's, else `full`.
fn channel(given: Option<&str>, record: Option<&SetupRecord>) -> Result<String, Value> {
    let name = given
        .or_else(|| record.map(|r| r.channel.as_str()))
        .unwrap_or("full");
    let name = if name == "candidate" { "beta" } else { name };
    if name == "full" || name == "beta" || branch_channel(name) {
        Ok(name.to_owned())
    } else {
        Err(refused(format!(
            "there is no channel {name:?}; use full, beta or branch-<name> (letters, digits, ., _ or -)"
        )))
    }
}

fn branch_channel(name: &str) -> bool {
    name.strip_prefix("branch-").is_some_and(|suffix| {
        !suffix.is_empty()
            && suffix
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-'))
    })
}

/// Records the channel and, where given, `kind`'s installed profile in the project file, keeping
/// what a newer golf wrote there.
fn read_record(root: &Path) -> io::Result<Option<SetupRecord>> {
    match fs::read(local_setup(root).join("record.json")) {
        Ok(bytes) => Ok(Some(serde_json::from_slice(&bytes)?)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}

fn update_record(root: &Path, change: impl FnOnce(&mut SetupRecord)) -> io::Result<()> {
    let folder = local_setup(root);
    fs::create_dir_all(&folder)?;
    let lock = fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(false)
        .open(folder.join("record.lock"))?;
    lock.lock()?;
    let previous = read_record(root)?;
    let mut record = previous.clone().unwrap_or_default();
    change(&mut record);
    if previous.as_ref() != Some(&record) {
        let mut temp = tempfile::NamedTempFile::new_in(&folder)?;
        serde_json::to_writer_pretty(temp.as_file_mut(), &record)?;
        temp.persist(folder.join("record.json"))?;
    }
    Ok(())
}

fn record(root: &Path, kind: Kind, channel: &str, profile: Option<Profile>) -> io::Result<()> {
    update_record(root, |record| {
        record.channel = channel.to_owned();
        if let Some(profile) = profile {
            let installed = record
                .harnesses
                .entry(kind.name().to_owned())
                .or_insert_with(|| InstalledSkills {
                    golf: String::new(),
                    profile: String::new(),
                    other: serde_json::Map::new(),
                });
            installed.golf = env!("CARGO_PKG_VERSION").to_owned();
            installed.profile = profile.name().to_owned();
        }
    })
}

/// Write the project's page helpers without rewriting its guidance.
fn install(root: &Path) -> Result<Option<Vec<String>>, Value> {
    let written = guidance::write_pages(root)
        .map_err(|e| refused(format!("writing golf page helpers: {e}")))?;
    if written.is_empty() {
        Ok(None)
    } else {
        Ok(Some(written))
    }
}

/// What one `golf setup` run carries from step to step: the agent's flags, the harness's results
/// file and the channel to record.
struct Asked<'a> {
    args: &'a Args,
    file: PathBuf,
    channel: String,
}

/// Runs `golf setup`; gives the reply to print.
pub(crate) fn run(setup: &mut Setup, args: &Args) -> Value {
    let (os, arch) = setup.platform;
    if !supported(setup.platform) {
        return json!({"complete": false, "stop": true,
            "tell_user": format!(
                "golf runs on Linux x86_64 with glibc 2.34 or later, on macOS arm64, and on \
                 Windows x64. It does not run on {os} {arch} in this release.")});
    }
    if let Some(url) = &args.page {
        return match page::record_guarded_env(
            &Project::new(setup.root),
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
            setup.env,
        ) {
            Ok(reply) => reply,
            Err(error) => refused(format!("recording artifact page: {error}")),
        };
    }
    if let Some(SetupCommand::Diagnose) = args.command {
        return diagnose(setup);
    }
    let kind = if args.no_page
        && args.harness.is_none()
        && Kind::detected(setup.env).is_none()
        && !Harness::claude_marker(setup.env)
        && (setup.env)("CODEX_THREAD_ID").is_none_or(|value| value.is_empty())
        && (setup.env)("CLAUDE_CODE_REMOTE").is_none()
    {
        Kind::Other
    } else {
        match resolve(setup.env, args.harness.as_deref(), args.harness_over_env) {
            Ok(kind) => kind,
            Err(reply) => return reply,
        }
    };
    let record_now = read_record(setup.root).ok().flatten();
    let channel = match channel(args.channel.as_deref(), record_now.as_ref()) {
        Ok(channel) => channel,
        Err(reply) => return reply,
    };
    let local_file = local_setup(setup.root).join(format!("{}.json", kind.name()));
    let loaded = saved_state(setup.root, Some(&setup.cache), kind);
    if args.no_page {
        if args.checks.iter().any(|check| check != "diagnostic") {
            return refused("--no-page accepts --check without a reported page result only");
        }
        let scratch = project_folder(&setup.cache, setup.root).join("run-check");
        return match probe_run_with_fallback(setup, &scratch) {
            Ok(_) => {
                json!({"complete": true, "summary": "Run check passed.", "diagnostic": {"run": "passed"}, "page": false, "next": FULL_CHECK})
            }
            Err(e) => {
                json!({"complete": false, "summary": "Run check failed.", "error": e.to_string(), "diagnostic": {"run": "failed"}, "page": false})
            }
        };
    }
    let folder = if local_file.exists() && writable(&local_setup(setup.root)).is_ok() {
        local_setup(setup.root)
    } else {
        match storage_folder(&setup.cache, setup.root, Some(kind)) {
            Ok(folder) => folder,
            Err(reply) => return reply,
        }
    };
    let file = folder.join(format!("{}.json", kind.name()));
    let session = session(kind, setup.env);
    let mut state = match args.redo {
        true => None,
        false => loaded,
    }
    .unwrap_or_else(|| State {
        harness: kind.name().to_owned(),
        ..State::default()
    });
    // Another session, an environment that decides the live page differently, or results another
    // golf measured, whose probes may differ: the probes run again; the demonstrations and what
    // the agent reported stay.
    let env = probed_env(setup.env);
    let another_golf = state.golf != env!("CARGO_PKG_VERSION");
    if state.session != session || state.env != env || another_golf {
        state.hosted_feed = None;
        state
            .checks
            .retain(|name, check| name != "live" || check.reported);
        state.complete = false;
    }
    // The set an earlier session wrote is not this session's own.
    if state.session != session {
        state.wrote = None;
        if kind.is_claude() {
            state.checks.remove("artifact");
        }
    }
    state.session = session.clone();
    state.env = env;
    state.golf = env!("CARGO_PKG_VERSION").to_owned();
    // A page from an older golf, or one deleted, cannot be read back: setup writes a new one.
    let root = setup.root;
    if let Some(check) = state.checks.get("artifact")
        && let Some(id) = check.found.get(SNAPSHOT_SITE)
    {
        match checkout_snapshot(root) {
            Ok(Some((site, digest))) if site == *id && Some(&digest) == check.expected.as_ref() => {
            }
            Ok(_) => {
                state.checks.remove("artifact");
                state.complete = false;
            }
            Err(error) => return refused(format!("reading the Site snapshot: {error}")),
        }
    } else {
        state.checks.retain(|name, check| {
            name != "artifact" || check.result != Outcome::Waiting || page_waits(root, check)
        });
    }
    if kind.is_claude() {
        let recorded_here =
            crate::page::recorded_for(&Project::new(root), session.as_deref()).unwrap_or(false);
        if recorded_here {
            state
                .checks
                .insert("artifact".into(), Check::new(Outcome::Passed, None));
        } else if state.check("artifact") == Some(Outcome::Passed) {
            state.checks.remove("artifact");
            state.complete = false;
        }
    }
    if state.hosted_feed.as_ref().is_some_and(|feed| {
        site::recorded(root)
            .is_none_or(|site| site.project_id != feed.site.project_id || site.url != feed.site.url)
            || (feed.result == "verified"
                && feed.generation != crate::live::generation(&Project::new(root)))
    }) {
        state.hosted_feed = None;
        state.complete = false;
    }
    let reports = args
        .checks
        .iter()
        .filter(|check| *check != "diagnostic")
        .cloned()
        .collect::<Vec<_>>();
    if let Err(reply) = apply_reports(root, kind, &mut state, &reports) {
        return match save(&file, &state) {
            Ok(()) => reply,
            Err(e) => refused(format!("saving setup's results: {e}")),
        };
    }
    let asked = Asked {
        args,
        file,
        channel,
    };
    if state.complete {
        return again(setup, &asked, kind, state);
    }
    checks(setup, &asked, kind, state)
}

/// Setup in a completed session: refreshes the live status and page helpers and returns a summary.
fn again(setup: &Setup, asked: &Asked, kind: Kind, mut state: State) -> Value {
    let Some(profile) = state.profile() else {
        return refused("setup has no supported profile; run golf setup --redo");
    };
    let live = matches!(profile, Profile::ClaudeLive | Profile::CodexLive);
    let mut notes = Vec::new();
    if live {
        let now = match state
            .session
            .as_deref()
            .is_some_and(|s| confirmed(setup.root, kind, s))
        {
            true => Outcome::Confirmed,
            false => Outcome::Candidate,
        };
        if let Some(check) = state.checks.get_mut("live") {
            check.result = now;
        }
    }
    if live && kind == Kind::ClaudeCode && asked.args.checks.iter().any(|c| c == "diagnostic") {
        let settings_root = claude::hook_root(setup.root, setup.env);
        if ["Stop", "UserPromptSubmit"].iter().any(|event| {
            claude::installed(&settings_root, setup.root, event)
                .ok()
                .flatten()
                != Some(claude::hook_entry_for(setup.exe, setup.root, event))
        }) {
            match claude::install(&settings_root, setup.exe, setup.root) {
                Ok(_) => notes.push(format!(
                    "golf wrote its Stop and UserPromptSubmit hooks into {} again.",
                    claude::settings_file(&settings_root).display()
                )),
                Err(e) => return refused(format!("writing the hook: {e}")),
            }
        }
    }
    let written = match install(setup.root) {
        Ok(written) => written,
        Err(reply) => return reply,
    };
    if written.is_some() {
        notes.push(
            "golf refreshed its page helpers and retired golf-owned old skill sets.".to_owned(),
        );
    }
    if let Err(e) = record(setup.root, kind, &asked.channel, Some(profile))
        .and_then(|()| save(&asked.file, &state))
    {
        return refused(format!("saving setup's results: {e}"));
    }
    let mut reply = completed(setup, asked.args, kind, &state, notes);
    if let Some(written) = written {
        reply["installed"] = json!(written);
    }
    reply
}

/// The checks this session has not done, then the profile they give.
fn checks(setup: &mut Setup, asked: &Asked, kind: Kind, mut state: State) -> Value {
    let file = asked.file.as_path();
    let Some(folder) = file.parent() else {
        return refused("setup state has no folder for the run check");
    };
    let scratch = folder.join("run-check");
    if asked.args.checks.iter().any(|check| check == "diagnostic") {
        match probe_run_with_fallback(setup, &scratch) {
            Ok(_) => {
                state
                    .checks
                    .insert("run".into(), Check::new(Outcome::Passed, None));
            }
            Err(RunCheckError::Storage { path, source }) => {
                return json!({"complete": false, "step": "run",
                    "error": format!("setup cannot write {}: {source}", path.display()),
                    "next": format!("Setup cannot write {}: {source}. Run {} again outside \
                        the sandbox (Claude Code: dangerouslyDisableSandbox; Codex: an escalated \
                        command).", path.display(), kind.setup_command())});
            }
            Err(RunCheckError::Failed(reason)) => {
                state.checks.insert(
                    "run".into(),
                    Check::new(Outcome::Failed, Some(reason.clone())),
                );
                let _ = save(file, &state);
                return json!({"complete": false, "stop": true, "harness": kind.name(),
                    "checks": public(&state.checks), "rules": RULES,
                    "summary": table::summary(kind, &state, outside_sandbox(kind, setup.env),
                        kind == Kind::ClaudeCode && claude::started_in(setup.env).is_some(),
                        setup.platform.0 == "windows"),
                    "tell_user": format!(
                        "golf cannot run a script in this environment, so I cannot use it here: \
                         {reason}. golf needs a shell with Python 3.11 or later on Linux x86_64 \
                         (glibc 2.34 or later), macOS arm64 or Windows x64.")});
            }
        }
    }
    let mut tell_user = Vec::new();
    let mut unchecked = None;
    if kind.has_live()
        && !state.checks.contains_key("live")
        && asked.args.checks.iter().any(|check| check == "diagnostic")
    {
        let probed = match setup.live_probe {
            Some(probe) => probe(kind),
            None => match kind {
                Kind::Codex => codex_live(setup.root, setup.env),
                _ => claude_live(setup.root, setup.exe, setup.env),
            },
        };
        match probed {
            Ok(found) => {
                state.checks.insert(
                    "live".into(),
                    Check {
                        advisory: found.advisory,
                        found: found.found,
                        ..Check::new(Outcome::Candidate, None)
                    },
                );
                if let Some(settings) = found.settings {
                    tell_user.push(format!(
                        "golf added Stop and UserPromptSubmit hooks to {}: after each of my turns \
                         it waits for the live page, so what you send on the page starts my next \
                         turn. Each user message also shares the latest page selection.",
                        settings.display()
                    ));
                }
            }
            Err(LiveCheckError::Sandboxed(reason))
                if kind == Kind::Codex
                    && checkout_snapshot(setup.root).is_ok_and(|snapshot| snapshot.is_some()) =>
            {
                state
                    .checks
                    .insert("live".into(), Check::new(Outcome::Unchecked, Some(reason)));
            }
            Err(LiveCheckError::Sandboxed(reason)) => {
                if let Err(e) = save(file, &state) {
                    return refused(format!("saving setup's results: {e}"));
                }
                return json!({"complete": false, "step": "live", "harness": kind.name(),
                    "reason": reason, "rules": RULES,
                    "next": "Start golf live open where commands run and read golf live status for command routes, page access and wake. If the page is unavailable, repair the stage route. Use golf setup --check live=failed only to choose another page profile."});
            }
            Err(LiveCheckError::Missing(reason)) => {
                state
                    .checks
                    .insert("live".into(), Check::new(Outcome::Failed, Some(reason)));
            }
            Err(remote @ LiveCheckError::Remote(_)) => {
                state.checks.insert(
                    "live".into(),
                    Check {
                        found: BTreeMap::from([(
                            harness::REMOTE.to_owned(),
                            "Codex has no folder on this machine".to_owned(),
                        )]),
                        ..Check::new(Outcome::Failed, Some(remote.to_string()))
                    },
                );
            }
            Err(LiveCheckError::Unchecked(reason)) => {
                unchecked = Some(format!(
                    "{} I'll check next whether I can publish pages for you instead.",
                    unchecked_live(&reason)
                ));
                state
                    .checks
                    .insert("live".into(), Check::new(Outcome::Unchecked, Some(reason)));
            }
        }
    }
    // The record goes only once a reply has the words, so they are said once and never lost.
    let old_site = match kind {
        Kind::Codex => old_check_site(&setup.cache),
        _ => None,
    };
    let said_old_site = || {
        if old_site.is_some() {
            let _ = fs::remove_file(setup.cache.join(OLD_SITE_FILE));
        }
    };
    tell_user.extend(old_site.clone());
    let live = matches!(
        state.check("live"),
        Some(Outcome::Candidate | Outcome::Confirmed)
    );
    let profile = if live {
        kind.live_profile()
    } else if let Some(artifact) = kind.artifact_profile() {
        match state.check("artifact") {
            Some(Outcome::Passed) => artifact,
            Some(Outcome::Failed) => {
                if let Err(e) = save(file, &state) {
                    return refused(format!("saving setup's results: {e}"));
                }
                let reason = state
                    .checks
                    .get("artifact")
                    .and_then(|check| check.reason.as_deref())
                    .unwrap_or("the page could not be published");
                return json!({"complete": false, "harness": kind.name(),
                    "checks": public(&state.checks), "rules": RULES,
                    "summary": table::summary(kind, &state, outside_sandbox(kind, setup.env),
                        kind == Kind::ClaudeCode && claude::started_in(setup.env).is_some(),
                        setup.platform.0 == "windows"),
                    "error": format!("Artifact page check failed: {reason}; no page profile is available for this session."),
                    "tell_user": format!("The page could not be published: {reason}. Continue CAD work and repair the renderer stage; do not claim a page is available. Run golf setup --redo to retry.")});
            }
            _ => match artifact_step(setup, kind, &mut state) {
                Ok(mut step) => {
                    if let Err(e) = save(file, &state) {
                        return refused(format!("saving setup's results: {e}"));
                    }
                    step["harness"] = json!(kind.name());
                    step["rules"] = json!(RULES);
                    step["checks"] = json!(public(&state.checks));
                    // Say when a check could not finish before asking for the next step.
                    tell_user.extend(unchecked);
                    // golf cannot tell every remote workspace by itself; the agent knows where
                    // its commands run.
                    let ask_remote = kind == Kind::Codex
                        && step.get("snapshot").is_none()
                        && state.checks.get("live").is_some_and(|live| {
                            live.result == Outcome::Failed
                                && !live.reported
                                && !live.found.contains_key(harness::REMOTE)
                        });
                    let first = [
                        (!tell_user.is_empty())
                            .then_some("First tell the user what tell_user says."),
                        ask_remote.then_some(ASK_REMOTE),
                    ];
                    if !tell_user.is_empty() {
                        step["tell_user"] = json!(tell_user.join("\n\n"));
                    }
                    step["next"] = json!(
                        first
                            .into_iter()
                            .flatten()
                            .chain(step["next"].as_str())
                            .collect::<Vec<_>>()
                            .join(" ")
                    );
                    said_old_site();
                    return step;
                }
                Err(e) => return refused(format!("writing the check page: {e}")),
            },
        }
    } else {
        return refused(match kind {
            Kind::OpenaiChat => golf_guidance::CHATGPT_CHAT_NOTE,
            _ => {
                "This host has no supported page profile; use Claude Code, remote Claude or Codex."
            }
        });
    };
    let mut reply = finish(setup, asked, kind, state, profile, tell_user);
    if reply.get("tell_user").is_some() {
        said_old_site();
    }
    if reply["complete"] == true {
        reply["rules"] = json!(RULES);
    }
    reply
}

const SNAPSHOT_SITE: &str = "snapshot_site";

fn checkout_snapshot(root: &Path) -> io::Result<Option<(String, String)>> {
    let hosting = match crate::live::confined(root, ".openai/hosting.json") {
        Ok(path) => path,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error),
    };
    let config: Value = serde_json::from_slice(&fs::read(hosting)?)?;
    let (Some(id), Some(directory)) = (
        config["project_id"].as_str(),
        config["static"]["directory"].as_str(),
    ) else {
        return Ok(None);
    };
    let catalog = match crate::live::confined(root, &format!("{directory}/golf/project.json")) {
        Ok(path) => path,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error),
    };
    let bytes = fs::read(catalog)?;
    let data: Value = serde_json::from_slice(&bytes)?;
    Ok(data["models"]
        .is_object()
        .then(|| (id.to_owned(), format!("{:x}", Sha256::digest(bytes)))))
}

/// The artifact step: remote Claude publishes a stage; Codex retains its Site check.
fn artifact_step(setup: &Setup, kind: Kind, state: &mut State) -> io::Result<Value> {
    if kind.is_claude() {
        state
            .checks
            .insert("artifact".into(), Check::new(Outcome::Waiting, None));
        return Ok(json!({
            "complete": false,
            "step": "artifact",
            "next": "Run golf page prepare --out <dir>, publish its renderer stage privately with all supporting files, call declare_capabilities, and check the actual audience before uploading model data. Record the page with golf page record --url <url> --slug <uuid> --audience private (or golf setup --page <url> --slug <uuid> --audience private). For org, users, or public, first get the user's approval and pass --confirmed-by-user (plus --title <title> for public). If the page belongs to another session, ask before --replace-other-session. Act on the returned page.next (call upload_asset then pipe its reply to golf page deliver, or call db_write_files). Read the page's golf_context/runtime acknowledgement; only a matching generation and catalog confirms the stage loaded. If no acknowledgement arrives, say the page has not confirmed loading, run golf setup diagnose and repair or retry the stage. The stage acknowledgement is the check; do not publish a separate check page."
        }));
    }
    let root = setup.root;
    if let Some((project_id, digest)) = checkout_snapshot(root)? {
        state.checks.insert(
            "artifact".into(),
            Check {
                expected: Some(digest),
                found: BTreeMap::from([(SNAPSHOT_SITE.to_owned(), project_id.clone())]),
                ..Check::new(Outcome::Waiting, None)
            },
        );
        return Ok(json!({
            "complete": false, "step": "artifact",
            "snapshot": {"project_id": project_id, "catalog": "golf/project.json", "host_readback": "pending"},
            "next": "This checkout contains a static Golf Site snapshot. Use get_site for the given project_id and check its active deployment. With authenticated read access, fetch golf/project.json from that Site and compute the SHA-256 of the response bytes. Run golf setup --check artifact=<hosted SHA-256>. Keep credentials private. This checks the hosted snapshot; live updates and browser rendering require separate checks."
        }));
    }
    let waiting = state
        .checks
        .get("artifact")
        .filter(|check| page_waits(root, check))
        .and_then(|check| {
            let token = check.expected.clone()?;
            Some((publish_action(root, CHECK_FOLDER, json!({}))?, token))
        });
    let (publish, token) = match waiting {
        Some(waiting) => waiting,
        None => {
            let token = token();
            let publish = write_check_page(root, &token)?;
            state.checks.insert(
                "artifact".into(),
                Check {
                    expected: Some(token.clone()),
                    ..Check::new(Outcome::Waiting, None)
                },
            );
            (publish, token)
        }
    };
    let place = (kind == Kind::Codex).then(|| SitePlace::check(root));
    let mut step = json!({
        "complete": false,
        "step": "artifact",
        "next": artifact_steps(kind, &publish, &check_script(&token), place.as_ref()),
        "publish": publish,
    });
    if let Some(place) = &place {
        place.ask(&mut step);
    }
    Ok(step)
}

/// A reply of `golf setup diagnose` that refuses; it has no `complete`, as it is not setup's.
fn diagnose_refused(error: impl Into<String>) -> Value {
    json!({"step": "diagnose", "error": error.into()})
}

fn diagnose(setup: &mut Setup) -> Value {
    let folder = match storage_folder(&setup.cache, setup.root, None) {
        Ok(folder) => folder,
        Err(reply) => {
            return diagnose_refused(
                reply["error"]
                    .as_str()
                    .unwrap_or("setup cannot write its folders"),
            );
        }
    };
    let scratch = folder.join("run-check");
    let transfer = match probe_run_with_fallback(setup, &scratch) {
        Ok(transfer) => transfer,
        Err(RunCheckError::Storage { path, source }) => {
            return diagnose_refused(format!(
                "golf cannot write {}: {source}. Run golf setup diagnose outside the sandbox \
                 (Claude Code: dangerouslyDisableSandbox; Codex: an escalated command).",
                path.display()
            ));
        }
        Err(RunCheckError::Failed(reason)) => {
            return diagnose_refused(format!(
                "golf cannot run a script here, so the page has no model: {reason}"
            ));
        }
    };
    let runtime = match setup
        .runtime
        .clone()
        .map(Ok)
        .unwrap_or_else(|| crate::live::runtime_assets().map(|assets| assets.folder))
    {
        Ok(runtime) => runtime,
        Err(error) => return diagnose_refused(format!("loading the page runtime: {error}")),
    };
    let (code, publish) =
        match write_diagnose_page(setup.root, &runtime, &transfer, random() % CODE_RANGE) {
            Ok(written) => written,
            Err(e) => return diagnose_refused(format!("writing the diagnose page: {e}")),
        };
    let kind = Kind::detected(setup.env);
    let place = (kind == Some(Kind::Codex)).then(|| SitePlace::diagnose(setup.root));
    let ask = "Ask the user to open it and read you the rows. The database row counts only for \
               Claude's artifacts; elsewhere golf's pages use no database.";
    let read = match kind {
        Some(kind) if kind.is_claude() => {
            "Check that the host took every file with mcp__claude-artifacts__list_files {slug}. \
             After the user opens the page, read its rows with mcp__claude-artifacts__db_get \
             {slug, path: \"diagnose/latest\"}; where that has no document, ask the user to read \
             you the rows."
                .to_owned()
        }
        Some(Kind::Codex) => {
            format!(
                "The page is at <the Site's URL>/{DIAGNOSE_FOLDER}/, until the project's next \
                 page is published. {ask}"
            )
        }
        _ => ask.to_owned(),
    };
    let mut reply = json!({
        "step": "diagnose",
        "publish": publish,
        "expected_code": code,
        "next": format!(
            "Publish {} as ONE page, with every file in publish.files as a separate supporting \
             file at its key's path, unchanged. {} Then give the user the link. The page tries, \
             one row each: a separate script, a module import, a fetch of a text file, the \
             worker, WebAssembly, binary data, the code (expected_code when the model came back \
             from the kernel right), and a database write. Each row says passed or failed, with \
             the error. {read} Tell the user which rows failed: those are what this host cannot \
             serve for golf's pages. golf setup does not use these results.",
            publish["entry"].as_str().unwrap_or("index.html"),
            publish_steps(kind, &publish, place.as_ref()),
        ),
    });
    if let Some(place) = &place {
        place.ask(&mut reply);
    }
    reply
}

fn probe_run_with_fallback(setup: &mut Setup, scratch: &Path) -> Result<Vec<u8>, RunCheckError> {
    match probe_run(setup, scratch) {
        Err(RunCheckError::Storage { path, source })
            if !path.starts_with(local_setup(setup.root)) =>
        {
            let local = local_setup(setup.root).join("run-check");
            probe_run(setup, &local).map_err(|error| match error {
                RunCheckError::Storage {
                    path: local_path,
                    source: local_error,
                } => RunCheckError::Storage {
                    path: local_path,
                    source: io::Error::other(format!(
                        "{}: {source}; {}: {local_error}",
                        path.display(),
                        local.display()
                    )),
                },
                other => other,
            })
        }
        result => result,
    }
}

/// Build and reopen a diagnostic model in a scratch project.
fn probe_run(setup: &mut Setup, scratch: &Path) -> Result<Vec<u8>, RunCheckError> {
    let storage = |source| RunCheckError::Storage {
        path: scratch.to_owned(),
        source,
    };
    let _ = fs::remove_dir_all(scratch);
    fs::create_dir_all(scratch).map_err(storage)?;
    fs::write(scratch.join("check.py"), CHECK_SCRIPT).map_err(storage)?;
    (setup.run_probe)(scratch)
}

/// The checks as the agent sees them: without the artifact page's token.
fn public(checks: &BTreeMap<String, Check>) -> BTreeMap<String, Check> {
    checks
        .iter()
        .map(|(name, check)| {
            (
                name.clone(),
                Check {
                    expected: None,
                    ..check.clone()
                },
            )
        })
        .collect()
}

/// Records `profile`, saves the state, and gives the reply that ends setup.
fn finish(
    setup: &Setup,
    asked: &Asked,
    kind: Kind,
    mut state: State,
    profile: Profile,
    mut tell_user: Vec<String>,
) -> Value {
    let live = matches!(profile, Profile::ClaudeLive | Profile::CodexLive);
    state.profile = Some(profile.name().to_owned());
    // Kept for the run that answers a stop at the skills folder: it does the checks it lacks and
    // comes here again.
    if let Err(e) = save(&asked.file, &state) {
        return refused(format!("saving setup's results: {e}"));
    }
    let written = match install(setup.root) {
        Ok(written) => written,
        Err(mut reply) => {
            if !tell_user.is_empty() {
                reply["tell_user"] = json!(tell_user.join("\n\n"));
            }
            return reply;
        }
    };
    state.complete = profile != Profile::CodexArtifact
        || site::recorded(setup.root).is_none()
        || state.hosted_feed.is_some()
        || state.snapshot_site().is_some();
    if let Err(e) = record(setup.root, kind, &asked.channel, Some(profile))
        .and_then(|()| save(&asked.file, &state))
    {
        return refused(format!("saving setup's results: {e}"));
    }
    if !live
        && !(profile == Profile::CodexArtifact
            && (site::recorded(setup.root).is_some() || state.snapshot_site().is_some()))
    {
        let windows = setup.platform.0 == "windows";
        tell_user.push(no_live_message(kind, state.checks.get("live"), windows));
    }
    let mut notes = Vec::new();
    if let Some(check) = state
        .checks
        .get("artifact")
        .filter(|c| c.result == Outcome::Failed)
    {
        notes.push(format!(
            "The artifact check failed: {}.",
            check.reason.as_deref().unwrap_or("no reason given")
        ));
    }
    // Where golf does not know the host, or the agent could publish but not show the script.
    let wrong = state
        .checks
        .get("artifact")
        .and_then(|c| c.reason.as_deref())
        == Some(WRONG_REPORTS);
    if wrong || kind.artifact_profile().is_none() {
        notes.push(DIAGNOSE_LINE.to_owned());
    }
    let mut reply = completed(setup, asked.args, kind, &state, notes);
    reply["installed"] = json!(written.unwrap_or_default());
    if !tell_user.is_empty() {
        reply["tell_user"] = json!(tell_user.join("\n\n"));
    }
    reply
}

/// Whether this command runs outside the harness's sandbox, where golf can tell: for Claude Code
/// from its network; for Codex only that it does not, when it cannot listen.
fn outside_sandbox(kind: Kind, env: Env) -> Option<bool> {
    match kind {
        Kind::ClaudeCode => harness::sandboxed(env).map(|sandboxed| !sandboxed),
        Kind::Codex => std::net::TcpListener::bind(("127.0.0.1", 0))
            .is_err()
            .then_some(false),
        _ => None,
    }
}

/// The reply for a harness whose setup is complete.
fn completed(
    setup: &Setup,
    args: &Args,
    kind: Kind,
    state: &State,
    mut notes: Vec<String>,
) -> Value {
    let Some(profile) = state.profile() else {
        return refused("setup has no supported profile; run golf setup --redo");
    };
    let skills = json!([
        "golf",
        format!("golf-cad/sessions/{profile}.md"),
        format!("golf-pages/sessions/{profile}.md")
    ]);
    let live = matches!(profile, Profile::ClaudeLive | Profile::CodexLive);
    let confirmed = state.check("live") == Some(Outcome::Confirmed);
    // Read once, so the notes and the table say the same.
    let started = match kind {
        Kind::ClaudeCode => claude::started_in(setup.env),
        _ => None,
    };
    let mut next = "Continue with the requested CAD task.".to_owned();
    if live && args.checks.iter().any(|check| check == "diagnostic") {
        next += match kind {
            Kind::Codex => {
                " If using the local live page, run golf live open where commands run as a persistent background command; read golf live status before promising interaction. Give the user the URL only if they can reach it; otherwise repair the stage route or use a renderer stage their browser can reach."
            }
            _ => {
                " If using the local live page, run golf live open where commands run (Bash with run_in_background); read golf live status before promising interaction. Give the user the URL only if they can reach it; otherwise repair the stage route or use a renderer stage their browser can reach."
            }
        };
        if !confirmed {
            next += " Do not promise live interaction until the first page event is answered. If the page is unavailable, keep working in chat.";
        }
        notes.extend(live_notes(
            setup.root,
            kind,
            setup.env,
            setup.platform,
            started.as_deref(),
        ));
    } else if profile == Profile::CodexArtifact && site::recorded(setup.root).is_none() {
        next += " To visualise CAD commands live on the project's ChatGPT Site root (/), start `golf live open` as a persistent background command and connect it with `golf live site-connect`; publish review, spin or custom sub-pages with `python3 .golf/pages/site.py` so the top bar on `/` links them.";
    }
    let advisory = state
        .checks
        .get("live")
        .filter(|_| live)
        .and_then(|check| check.advisory.as_deref());
    let mut reply = json!({
        "complete": true,
        "harness": kind.name(),
        "profile": profile.name(),
        "checks": public(&state.checks),
        "summary": if !args.checks.is_empty() || state.checks.values().any(|check| check.result == Outcome::Failed) {
            Some(table::summary(kind, state, outside_sandbox(kind, setup.env), started.is_some(), setup.platform.0 == "windows"))
        } else { None },
        "skills": skills,
        "notes": notes,
        "next": next,
    });
    if profile == Profile::CodexArtifact
        && let Some(id) = state.snapshot_site()
    {
        reply["hosted"] = json!({"project_id":id,"pages":"verified","activity":"snapshot_only","model":"verify_each_revision","page_replies":"not_supported"});
        reply["next"] = json!(
            "The hosted catalog matched the project's static snapshot. Verify the visible model separately. Reply in chat."
        );
    } else if profile == Profile::CodexArtifact
        && let Some(site) = site::recorded(setup.root)
    {
        let result = state
            .hosted_feed
            .as_ref()
            .map_or("pending", |feed| feed.result.as_str());
        reply["hosted"] = json!({"pages":"verified", "activity":result, "model":"verify_each_revision", "page_replies":"not_supported"});
        reply["complete"] = json!(result != "pending");
        if result == "pending" {
            reply["step"] = json!("site-feed");
            reply["probe_message"] = json!(format!("Checking live connection {}", token()));
            reply["next"] = json!(format!(
                "Continue on the approved Site {}. Reuse the retained shell, live process and verifier prepared before deployment. Continue at the credential step once the intended deployment is active. After a restart, run site-connect with {{}} in the new retained shell to reuse the local key. Supply a fresh Site bearer token. A reused key needs no verifier update or redeployment. Post probe_message and verify that exact message on the hosted side. After readback run golf setup --check site-feed=verified. If live push fails, deploy and verify the snapshot, then report site-feed=snapshot_only. If both fail, report site-feed=unavailable and explain the failed capability. Verify the first model after its run. Reply in the main chat.",
                site.name
            ));
        } else {
            reply["next"] = json!(format!(
                "{next} Report the Site activity result ({result}), and verify each new model on the hosted side. Reply in the main chat."
            ));
        }
    }
    if let Some(advisory) = advisory {
        reply["advisory"] = json!(advisory);
    }
    reply
}

pub(crate) fn hosted_codex_setup(
    root: &Path,
    env: Env,
    record: &crate::project::ProjectFile,
) -> bool {
    if Kind::detected(env) != Some(Kind::Codex) {
        return false;
    }
    let state = saved_state(root, cache_folder(env).as_deref(), Kind::Codex)
        .filter(|state| state.env == probed_env(env));
    state.map_or_else(
        || match read_record(root)
            .ok()
            .flatten()
            .as_ref()
            .and_then(|setup| setup.harnesses.get("codex"))
        {
            Some(installed) => installed.profile == Profile::CodexArtifact.name(),
            None => record
                .chatgpt_site
                .as_ref()
                .is_some_and(|site| site.other.contains_key(crate::live::site_push::VERIFIER)),
        },
        |state| {
            !matches!(
                state.check("live"),
                Some(Outcome::Candidate | Outcome::Confirmed)
            ) && (state.profile() == Some(Profile::CodexArtifact)
                || state.check("artifact") == Some(Outcome::Waiting))
        },
    )
}

/// Whether setup recorded, for the environment of this Codex session, that its commands run on a
/// remote workspace. Setup need not be complete: it may wait for the user to approve a Site.
pub(crate) fn reported_remote(root: &Path, env: Env) -> bool {
    Kind::detected(env) == Some(Kind::Codex)
        && saved_state(root, cache_folder(env).as_deref(), Kind::Codex)
            .filter(|state| state.env == probed_env(env))
            .and_then(|mut state| state.checks.remove("live"))
            .is_some_and(|live| live.reported && live.found.contains_key(harness::REMOTE))
}

/// Where the environment differs from what setup recorded for this harness in `root`; `None`
/// where it matches, where setup has not run (it is optional, and commands work without it), or
/// where nothing runs golf that setup knows.
pub(crate) fn mismatch(root: &Path, env: Env) -> Option<String> {
    let kind = Kind::detected(env)?;
    let cache = cache_folder(env);
    let state = saved_state(root, cache.as_deref(), kind).filter(|s| s.complete)?;
    let now = probed_env(env);
    let changed = PROBED
        .into_iter()
        .filter(|name| state.env.get(*name) != now.get(*name))
        .collect::<Vec<_>>();
    match changed.is_empty() {
        true => None,
        false => Some(format!(
            "this session differs from the one golf setup checked ({}); run golf setup",
            changed.join(", ")
        )),
    }
}

/// Seconds the newest version found is kept, and the request's time limit in seconds.
const NEWEST_KEPT: u64 = 86_400;
const NEWEST_SECONDS: &str = "3";

/// The latest version or build on `channel`: one short request, cached for a day. A failed lookup
/// is also cached, and never causes an error in context. `GOLF_NO_UPDATE_CHECK=1` turns it off.
pub(crate) fn newest(channel: &str, env: Env) -> Option<String> {
    newest_with(channel, env, |url| {
        std::process::Command::new("curl")
            .args(["-fsSL", "--max-time", NEWEST_SECONDS, url])
            .output()
            .ok()
            .filter(|output| output.status.success())
            .and_then(|output| serde_json::from_slice(&output.stdout).ok())
    })
}

fn newest_with(
    channel: &str,
    env: Env,
    fetch: impl FnOnce(&str) -> Option<Value>,
) -> Option<String> {
    if env("GOLF_NO_UPDATE_CHECK").is_some_and(|value| !value.is_empty() && value != "0") {
        return None;
    }
    let channel = if channel == "candidate" {
        "beta"
    } else {
        channel
    };
    if channel != "full" && channel != "beta" && !branch_channel(channel) {
        return None;
    }
    let field = if channel == "full" {
        "version"
    } else {
        "build"
    };
    let cache = cache_folder(env)?.join(format!("newest-{channel}.json"));
    let now = crate::project::now();
    if let Some(kept) = fs::read(&cache)
        .ok()
        .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
        .filter(|kept| {
            kept["checked"]
                .as_u64()
                .is_some_and(|t| now.saturating_sub(t) < NEWEST_KEPT)
        })
    {
        return if channel == "beta" {
            Some(format!(
                "{}|{}",
                kept["version"].as_str()?,
                kept["build"].as_str()?
            ))
        } else {
            kept[field].as_str().map(str::to_owned)
        };
    }
    let url = if channel == "full" {
        "https://pypi.org/pypi/design-once/json".to_owned()
    } else if channel == "beta" {
        "https://raw.githubusercontent.com/designonce/DesignOnce/plugin/beta/plugins/design-once/skills/design-once/golf.json".to_owned()
    } else {
        format!(
            "https://github.com/designonce/golf-live/releases/download/{channel}/{channel}.json"
        )
    };
    let found = fetch(&url).and_then(|index| {
        if channel == "full" {
            index["info"]["version"].as_str().map(str::to_owned)
        } else if channel == "beta" {
            let version = index["version"].as_str()?;
            let build = index["build_id"][std::env::consts::OS]
                .as_str()
                .and_then(crate::build_id::parse)?;
            (index["channel"] == "beta"
                && index["protocol"] == golf_live_protocol::PROTOCOL_VERSION.trim()
                && version_key(version).is_some())
            .then(|| format!("{version}|{build}"))
        } else if index["tag"] == channel {
            // Each platform's wheel has its own build id.
            index["builds"][std::env::consts::OS]
                .as_str()
                .and_then(crate::build_id::parse)
        } else {
            None
        }
    });
    if let Some(folder) = cache.parent() {
        let _ = fs::create_dir_all(folder);
    }
    let beta = (channel == "beta")
        .then(|| found.as_deref()?.split_once('|'))
        .flatten();
    let _ = fs::write(
        &cache,
        json!({"checked": now,
            "version": if channel == "full" { found.as_deref() } else { beta.map(|(v, _)| v) },
            "build": if channel == "full" { None } else if channel == "beta" { beta.map(|(_, b)| b) } else { found.as_deref() }})
        .to_string(),
    );
    found
}

/// A version as numbers that compare in release order: `0.1.0-rc.3` and `0.1.0rc3` alike, and a
/// release after its candidates.
fn version_key(version: &str) -> Option<[u64; 5]> {
    let (base, pre) = match version.find(|c: char| c == '-' || c.is_ascii_alphabetic()) {
        Some(at) => (&version[..at], version[at..].trim_start_matches(['-', '.'])),
        None => (version, ""),
    };
    let mut numbers = base.split('.').map(|n| n.parse::<u64>().ok());
    let [major, minor, patch] = [numbers.next()??, numbers.next()??, numbers.next()??];
    let pre = pre.replace('.', "");
    // PEP 440 order: dev < alpha < beta < rc < final.
    let (phase, number) = match pre.as_str() {
        "" => (4, 0),
        p => {
            let at = p.find(|c: char| c.is_ascii_digit()).unwrap_or(p.len());
            let phase = match &p[..at] {
                "dev" => 0,
                "a" | "alpha" => 1,
                "b" | "beta" => 2,
                "rc" => 3,
                _ => return None,
            };
            (phase, p[at..].parse().ok()?)
        }
    };
    Some([major, minor, patch, phase, number])
}

/// Only the profile setup confirmed for this harness and session.
pub(crate) fn current_profile(root: &Path, env: Env) -> Option<Profile> {
    let kind = Kind::detected(env)?;
    saved_state(root, cache_folder(env).as_deref(), kind)
        .filter(|state| {
            state.complete
                && state.session == session(kind, env)
                && state.env == probed_env(env)
                && state.golf == env!("CARGO_PKG_VERSION")
        })?
        .profile()
}

/// The detected harness and its completed session profile, plus setup differences and channel
/// updates. An unknown or ambiguous harness has no profile.
pub(crate) fn context(root: &Path, env: Env) -> Value {
    let record = read_record(root).ok().flatten();
    let mut said = serde_json::Map::new();
    let kind = Kind::detected(env);
    let profile = current_profile(root, env);
    said.insert("harness".into(), json!(kind.map(Kind::name)));
    said.insert("profile".into(), json!(profile.map(Profile::name)));
    if let Some(differs) = mismatch(root, env) {
        said.insert("differs".into(), json!(differs));
        said.insert("next".into(), json!("golf setup"));
    }
    if let Some(record) = &record {
        said.insert(
            "channel".into(),
            json!(if record.channel == "candidate" {
                "beta"
            } else {
                &record.channel
            }),
        );
        if let Some(latest) = newest(&record.channel, env)
            && let Some(message) = newer_message(&record.channel, &latest, crate::build_id::own())
        {
            said.insert("newer".into(), json!(message));
        }
    }
    Value::Object(said)
}

fn newer_message(channel: &str, latest: &str, own_build: Option<&str>) -> Option<String> {
    let channel = if channel == "candidate" {
        "beta"
    } else {
        channel
    };
    if channel == "full" {
        (version_key(latest) > version_key(env!("CARGO_PKG_VERSION"))).then(|| {
            format!(
                "golf {latest} is out on the full channel; this is {}. When the user asks, refresh the design-once marketplace and update design-once@design-once, then ask /design-once:design-once update (full installs from PyPI), then run golf setup.",
                env!("CARGO_PKG_VERSION")
            )
        })
    } else {
        let mut newer_version = false;
        let latest_build = if channel == "beta" {
            let (version, build) = latest.split_once('|')?;
            let current = version_key(env!("CARGO_PKG_VERSION"))?;
            let available = version_key(version)?;
            if available < current {
                return None;
            }
            newer_version = available > current;
            build
        } else {
            latest
        };
        own_build.filter(|build| newer_version || *build != latest_build).map(|_| {
            let plugin = if channel == "beta" {
                "design-once-beta".to_owned()
            } else {
                format!("design-once-{}", channel.strip_prefix("branch-").unwrap_or(channel))
            };
            let marketplace = if channel == "beta" { "design-once" } else { "golf-live" };
            let instructions = if channel == "beta" {
                "Beta installs from PyPI.".to_owned()
            } else {
                format!("In Claude Code: claude plugin marketplace update golf-live; claude plugin update {plugin}@golf-live. In Codex: codex plugin marketplace upgrade golf-live; codex plugin add {plugin}@golf-live.")
            };
            format!(
                "A newer build is out on the {channel} channel. With the user's permission before replacing a working golf, refresh the {marketplace} marketplace, update {plugin}@{marketplace}, then ask /{plugin}:design-once update and run golf setup. {instructions}"
            )
        })
    }
}

mod table;
#[cfg(test)]
mod tests;
