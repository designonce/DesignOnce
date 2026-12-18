/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use std::collections::BTreeMap;

use clap::Parser;

use super::*;

/// A project folder and a cache folder for one test, removed when dropped.
struct Folders {
    root: PathBuf,
    cache: PathBuf,
    runtime: PathBuf,
}

impl Folders {
    fn new(name: &str) -> Self {
        let base = std::env::var_os("TMPDIR").map_or_else(std::env::temp_dir, PathBuf::from);
        let top = base.join(format!("golf-setup-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&top);
        let folders = Self {
            root: top.join("project"),
            cache: top.join("cache"),
            runtime: top.join("runtime"),
        };
        fs::create_dir_all(&folders.root).expect("a project folder");
        fs::create_dir_all(&folders.runtime).expect("a runtime folder");
        for name in crate::live::runtime_file_names() {
            fs::write(folders.runtime.join(name), name).expect("a runtime file");
        }
        folders
    }
}

impl Drop for Folders {
    fn drop(&mut self) {
        if let Some(top) = self.root.parent() {
            let _ = fs::remove_dir_all(top);
        }
    }
}

type Pairs = Vec<(&'static str, String)>;

fn environment(pairs: &Pairs) -> impl Fn(&str) -> Option<String> + '_ {
    move |name| {
        pairs
            .iter()
            .find(|(key, _)| *key == name)
            .map(|(_, value)| value.clone())
    }
}

/// What the environment of each harness golf finds has.
fn harness_env(kind: Kind, cache: &Path, session: &str) -> Pairs {
    let mut pairs = vec![("GOLF_SETUP_CACHE", cache.display().to_string())];
    match kind {
        Kind::ClaudeCode => pairs.extend([
            ("CLAUDE_CODE_SESSION_ID", session.to_owned()),
            ("CLAUDE_CODE_ENTRYPOINT", "cli".to_owned()),
        ]),
        Kind::ClaudeRemote => pairs.extend([
            ("CLAUDE_CODE_SESSION_ID", session.to_owned()),
            ("CLAUDE_CODE_REMOTE", "true".to_owned()),
        ]),
        Kind::Codex => pairs.push(("CODEX_THREAD_ID", session.to_owned())),
        _ => {}
    }
    pairs
}

/// What the fake live check finds: an error starting `sandbox:` is the sandbox's, and one starting
/// `unchecked:` a check golf could not finish.
type Live = Result<Option<String>, String>;

/// A run of `golf setup` with a fake run check, and a live check that gives `live`.
fn setup_once(
    folders: &Folders,
    pairs: &Pairs,
    platform: (&str, &str),
    args: &Args,
    live: Live,
    run_result: Result<Vec<u8>, String>,
) -> Value {
    setup_with(folders, pairs, platform, args, live, run_result, true)
}

fn setup_with(
    folders: &Folders,
    pairs: &Pairs,
    platform: (&str, &str),
    args: &Args,
    live: Live,
    run_result: Result<Vec<u8>, String>,
    runtime: bool,
) -> Value {
    let env = environment(pairs);
    let mut runs = |_: &Path| run_result.clone().map_err(RunCheckError::Failed);
    let probe = move |_: Kind| match live.clone() {
        Ok(settings) => Ok(LiveFound {
            settings: settings.map(PathBuf::from),
            ..LiveFound::default()
        }),
        Err(reason) => Err(
            match (
                reason.strip_prefix("sandbox:"),
                reason.strip_prefix("unchecked:"),
            ) {
                (Some(reason), _) => LiveCheckError::Sandboxed(reason.to_owned()),
                (_, Some(reason)) => LiveCheckError::Unchecked(reason.to_owned()),
                _ => LiveCheckError::Missing(reason),
            },
        ),
    };
    let mut setup = Setup {
        root: &folders.root,
        exe: Path::new("/golf"),
        env: &env,
        cache: env("GOLF_SETUP_CACHE").map_or_else(|| folders.cache.clone(), PathBuf::from),
        platform,
        run_probe: &mut runs,
        runtime: runtime.then(|| folders.runtime.clone()),
        live_probe: Some(&probe),
    };
    // Existing profile tests request the diagnostic path explicitly.
    let mut args = args.clone();
    if args.checks.is_empty() && !args.no_page {
        args.checks.push("diagnostic".to_owned());
    }
    run(&mut setup, &args)
}

/// The written check page's script: its name and its text.
fn page_script(folders: &Folders) -> (String, String) {
    let folder = folders.root.join(".golf/live/setup-check");
    let names = golf_guidance::files_in(&folder).expect("the check page's folder");
    let names = names.into_iter().collect::<Vec<_>>();
    let [script, index] = names.as_slice() else {
        panic!("two files: {names:?}");
    };
    assert_eq!(index, "index.html");
    let text = fs::read_to_string(folder.join(script)).expect("the script");
    (script.clone(), text)
}

const LINUX: (&str, &str) = ("linux", "x86_64");
const WINDOWS: (&str, &str) = ("windows", "x86_64");

/// What the agent gives.
fn args(harness: Option<&str>, checks: &[&str]) -> Args {
    Args {
        harness: harness.map(str::to_owned),
        checks: checks.iter().map(|c| (*c).to_owned()).collect(),
        ..Args::default()
    }
}

/// The rows of the table in a final reply: the feature, whether the session has it, and the note.
fn table_rows(reply: &Value) -> Vec<(String, String, String)> {
    let table = reply["summary"].as_str().expect("the table");
    let lines = table
        .lines()
        .skip_while(|line| !line.starts_with("| Feature | This session | Notes |"))
        .collect::<Vec<_>>();
    assert_eq!(lines.get(1), Some(&"| --- | --- | --- |"), "{table}");
    lines[2..]
        .iter()
        .map(|line| {
            let cells = line
                .trim_matches('|')
                .split(" | ")
                .map(|cell| cell.trim().to_owned())
                .collect::<Vec<_>>();
            let [feature, has, note] = cells.as_slice() else {
                panic!("three cells: {line}");
            };
            (feature.clone(), has.clone(), note.clone())
        })
        .collect()
}

/// Every file under `folder` and its text, but setup's record.
fn files(folder: &Path) -> BTreeMap<String, String> {
    golf_guidance::files_in(folder)
        .expect("the folder lists")
        .into_iter()
        .filter(|path| !path.ends_with(".golf-installed.json"))
        .map(|path| {
            let text = fs::read_to_string(folder.join(&path)).expect("a text file");
            (path, text)
        })
        .collect()
}

/// A recorded set from an older golf, without invoking its removed installer.
fn old_set(root: &Path, skills: &str, profile: Profile, name: &str) {
    use sha2::Digest;

    let folder = root.join(skills);
    let path = format!("{name}/SKILL.md");
    let text = format!("---\nname: {name}\n---\nOld golf instructions.\n");
    fs::create_dir_all(folder.join(name)).expect("old skill folder");
    fs::write(folder.join(&path), &text).expect("old skill text");
    let hash = format!("{:x}", sha2::Sha256::digest(text.as_bytes()));
    let record = json!({
        "sets": {profile.name(): {"golf": "0.1.0", "files": [path.clone()]}},
        "files": {path: hash},
    });
    fs::write(folder.join(".golf-installed.json"), record.to_string()).expect("old record");
}

#[test]
fn the_harness_comes_from_the_environment_or_the_agents_answer() {
    let folders = Folders::new("resolve");
    let cache = &folders.cache;
    let claude = harness_env(Kind::ClaudeCode, cache, "s");
    assert_eq!(
        resolve(&environment(&claude), None, false),
        Ok(Kind::ClaudeCode)
    );
    assert_eq!(
        resolve(&environment(&claude), Some("claude-code"), false),
        Ok(Kind::ClaudeCode)
    );
    let refused = resolve(&environment(&claude), Some("claude-remote"), false)
        .expect_err("confirmation required");
    assert!(
        refused["error"]
            .as_str()
            .is_some_and(|e| e.contains("CLAUDE_CODE_SESSION_ID"))
    );
    let none = Pairs::new();
    let asked = resolve(&environment(&none), None, false).expect_err("a question");
    assert!(
        asked["next"]
            .as_str()
            .is_some_and(|n| n.contains("--harness"))
    );
    assert_eq!(
        resolve(&environment(&none), Some("claude-remote"), false),
        Ok(Kind::ClaudeRemote)
    );
    assert_eq!(
        resolve(&environment(&none), Some("openai-chat"), false),
        Ok(Kind::OpenaiChat)
    );
    assert!(
        asked["next"]
            .as_str()
            .expect("harness choices")
            .contains("claude-remote")
    );
    assert!(
        !asked["next"]
            .as_str()
            .expect("harness choices")
            .contains("claude-chat")
    );
    assert_eq!(
        resolve(&environment(&none), Some("codex"), false),
        Ok(Kind::Codex)
    );
    assert_eq!(
        resolve(&environment(&none), Some("claude-code"), false),
        Ok(Kind::ClaudeCode)
    );
    assert!(resolve(&environment(&none), Some("cursor"), false).is_err());
}

#[test]
fn conflicting_harness_needs_confirmation_but_missing_and_ambiguous_signals_do_not() {
    let remote = vec![
        ("CLAUDE_CODE_REMOTE", "true".to_owned()),
        ("CLAUDE_CODE_SESSION_ID", "s".to_owned()),
    ];
    let conflict = resolve(&environment(&remote), Some("claude-code"), false)
        .expect_err("explicit confirmation required");
    assert_eq!(conflict["complete"], false);
    assert!(
        conflict["error"]
            .as_str()
            .expect("conflict")
            .contains("--harness-over-env")
    );
    assert!(
        conflict["error"]
            .as_str()
            .expect("conflict")
            .contains("CLAUDE_CODE_REMOTE")
    );
    assert_eq!(
        resolve(&environment(&remote), Some("claude-code"), true),
        Ok(Kind::ClaudeCode)
    );
    let mut ambiguous = remote;
    ambiguous.push(("CODEX_THREAD_ID", "t".to_owned()));
    let asked = resolve(&environment(&ambiguous), None, false).expect_err("choose harness");
    assert_eq!(asked["step"], "harness");
    assert!(
        asked["next"]
            .as_str()
            .expect("both markers")
            .contains("CODEX_THREAD_ID")
    );
    assert!(
        asked["next"]
            .as_str()
            .expect("both markers")
            .contains("CLAUDE_CODE_REMOTE")
    );
    assert_eq!(
        resolve(&environment(&ambiguous), Some("codex"), false),
        Ok(Kind::Codex)
    );
    assert_eq!(
        resolve(&environment(&ambiguous), Some("claude-remote"), false),
        Ok(Kind::ClaudeRemote)
    );
    let conflict = resolve(&environment(&ambiguous), Some("claude-code"), false)
        .expect_err("the cloud marker still requires confirmation");
    assert!(
        conflict["error"]
            .as_str()
            .expect("cloud conflict")
            .contains("--harness-over-env")
    );
    assert_eq!(
        resolve(&environment(&ambiguous), Some("claude-code"), true),
        Ok(Kind::ClaudeCode)
    );
    let uncertain = vec![
        ("CLAUDE_CODE_REMOTE", "false".to_owned()),
        ("CLAUDE_CODE_SESSION_ID", "s".to_owned()),
    ];
    assert_eq!(Kind::detected(&environment(&uncertain)), None);
    let asked = resolve(&environment(&uncertain), None, false).expect_err("unexpected cloud flag");
    assert!(
        asked["next"]
            .as_str()
            .expect("uncertainty")
            .contains("CLAUDE_CODE_REMOTE")
    );
    assert_eq!(
        resolve(&environment(&uncertain), Some("claude-code"), false),
        Ok(Kind::ClaudeCode)
    );
}

#[test]
fn setup_requires_confirmation_for_a_clear_conflict_even_in_headless_mode() {
    let folders = Folders::new("override");
    let remote = vec![("CLAUDE_CODE_REMOTE", "true".to_owned())];
    let mut selected = args(Some("claude-code"), &["diagnostic"]);
    selected.no_page = true;
    let refused = setup_once(
        &folders,
        &remote,
        LINUX,
        &selected,
        Ok(None),
        Ok(Vec::new()),
    );
    assert!(
        refused["error"]
            .as_str()
            .expect("conflict")
            .contains("--harness-over-env")
    );
    selected.harness_over_env = true;
    let accepted = setup_once(
        &folders,
        &remote,
        LINUX,
        &selected,
        Ok(None),
        Ok(Vec::new()),
    );
    assert_eq!(accepted["complete"], true, "{accepted:#}");
    let ambiguous = vec![
        ("CLAUDE_CODE_REMOTE", "true".to_owned()),
        ("CODEX_THREAD_ID", "t".to_owned()),
    ];
    let mut automatic = args(None, &["diagnostic"]);
    automatic.no_page = true;
    let asked = setup_once(
        &folders,
        &ambiguous,
        LINUX,
        &automatic,
        Ok(None),
        Ok(Vec::new()),
    );
    assert_eq!(asked["step"], "harness");
    let unmarked = setup_once(
        &folders,
        &Pairs::new(),
        LINUX,
        &automatic,
        Ok(None),
        Ok(Vec::new()),
    );
    assert_eq!(
        unmarked,
        json!({"complete": true, "summary": "Run check passed.",
        "diagnostic": {"run": "passed"}, "page": false, "next": FULL_CHECK})
    );
}

#[test]
fn claude_app_signals_select_the_artifact_harness() {
    let app = vec![
        ("CLAUDECODE", "1".to_owned()),
        ("CLAUDE_CODE_REMOTE", "true".to_owned()),
        ("CLAUDE_CODE_ENTRYPOINT", "remote_cowork".to_owned()),
        ("CLAUDE_CODE_SESSION_ORIGIN", "claude_ai_chat".to_owned()),
        ("CLAUDE_CODE_SESSION_ID", "app-session".to_owned()),
    ];
    assert_eq!(
        resolve(&environment(&app), None, false),
        Ok(Kind::ClaudeRemote)
    );
    assert_eq!(
        Kind::ClaudeRemote.artifact_profile(),
        Some(Profile::ClaudeArtifact)
    );
    assert_eq!(
        session(Kind::ClaudeRemote, &environment(&app)).as_deref(),
        Some("app-session")
    );
    let without_remote = app
        .iter()
        .filter(|(name, _)| *name != "CLAUDE_CODE_REMOTE")
        .cloned()
        .collect::<Pairs>();
    assert_eq!(
        resolve(&environment(&without_remote), None, false),
        Ok(Kind::ClaudeRemote)
    );
    let origin_only = vec![("CLAUDE_CODE_SESSION_ORIGIN", "claude_ai_chat".to_owned())];
    assert_eq!(
        resolve(&environment(&origin_only), None, false),
        Ok(Kind::ClaudeRemote)
    );
    let conflict = resolve(&environment(&origin_only), Some("codex"), false)
        .expect_err("a clear remote marker requires confirmation");
    assert!(
        conflict["error"]
            .as_str()
            .expect("conflict")
            .contains("CLAUDE_CODE_SESSION_ORIGIN")
    );
}

#[test]
fn fingerprint_includes_all_remote_claude_signals() {
    let base = vec![("CLAUDE_CODE_REMOTE", "true".to_owned())];
    for name in [
        "CLAUDE_CODE_REMOTE",
        "CLAUDE_CODE_ENTRYPOINT",
        "CLAUDE_CODE_SESSION_ORIGIN",
    ] {
        let pairs = base
            .iter()
            .filter(|(key, _)| *key != name)
            .cloned()
            .chain(std::iter::once((name, "changed".to_owned())))
            .collect::<Pairs>();
        assert_ne!(
            probed_env(&environment(&base)),
            probed_env(&environment(&pairs)),
            "{name}"
        );
    }
}

#[test]
fn an_unsupported_platform_stops_setup() {
    let folders = Folders::new("platform");
    let reply = setup_once(
        &folders,
        &Pairs::new(),
        ("macos", "x86_64"),
        &args(None, &[]),
        Ok(None),
        Ok(Vec::new()),
    );
    assert_eq!(reply["stop"], true);
    assert!(
        reply["tell_user"]
            .as_str()
            .is_some_and(|t| t.contains("macos x86_64"))
    );
    assert!(!folders.root.join("AGENTS.md").exists());
}

#[test]
fn a_failed_run_check_stops_setup() {
    let folders = Folders::new("run");
    let reply = setup_once(
        &folders,
        &Pairs::new(),
        LINUX,
        &args(Some("claude-remote"), &[]),
        Ok(None),
        Err("no Python".to_owned()),
    );
    assert_eq!(reply["stop"], true);
    assert_eq!(reply["checks"]["run"]["result"], "failed");
    assert!(
        reply["summary"]
            .as_str()
            .is_some_and(|table| table.contains("| Feature |"))
    );
    assert!(
        reply["tell_user"]
            .as_str()
            .is_some_and(|t| t.contains("no Python"))
    );
    assert!(!folders.root.join(".agents").exists());
}

/// Runs setup to the end for `kind` as the agent would, reporting the host's listing of the
/// artifact check page where `artifact` is `Some(true)` and its failure otherwise; gives the last
/// reply.
fn set_up(
    folders: &Folders,
    kind: Kind,
    platform: (&str, &str),
    live: Live,
    artifact: Option<bool>,
) -> Value {
    set_up_as(folders, &folders.cache, kind, platform, live, artifact)
}

/// As `set_up`, with the setup results in `cache`, as on another person's computer.
fn set_up_as(
    folders: &Folders,
    cache: &Path,
    kind: Kind,
    platform: (&str, &str),
    live: Live,
    artifact: Option<bool>,
) -> Value {
    let pairs = harness_env(kind, cache, "first");
    let named = Kind::detected(&environment(&pairs))
        .is_none()
        .then(|| kind.name());
    let reply = setup_once(
        folders,
        &pairs,
        platform,
        &args(named, &[]),
        live.clone(),
        Ok(b"transfer".to_vec()),
    );
    if reply["step"] != "artifact" {
        return reply;
    }
    assert_eq!(reply["complete"], false);
    assert!(reply.get("rules").is_some());
    assert!(reply["checks"]["artifact"].get("expected").is_none());
    if kind.is_claude() {
        assert!(reply.get("publish").is_none());
        assert!(
            reply["next"]
                .as_str()
                .is_some_and(|n| n.contains("golf page prepare --out"))
        );
        if artifact == Some(true) {
            let recorded = setup_once(
                folders,
                &pairs,
                platform,
                &Args {
                    page: Some("https://claude.ai/artifact/stage".to_owned()),
                    ..Args::default()
                },
                live.clone(),
                Ok(b"transfer".to_vec()),
            );
            assert_eq!(recorded["profile"], "claude-artifact");
            return setup_once(
                folders,
                &pairs,
                platform,
                &args(named, &[]),
                live,
                Ok(b"transfer".to_vec()),
            );
        }
    } else {
        let (script, _) = page_script(folders);
        assert!(reply["publish"]["files"].get(&script).is_some());
        assert!(reply["next"].as_str().is_some_and(|n| n.contains(&script)));
    }
    let report = match artifact {
        Some(true) => format!("artifact={}", page_script(folders).1),
        _ => "artifact=failed".to_owned(),
    };
    setup_once(
        folders,
        &pairs,
        platform,
        &args(named, &[&report]),
        live,
        Ok(b"transfer".to_vec()),
    )
}

#[test]
fn each_harness_gets_exactly_its_rendered_set_in_its_folder() {
    let cases = [
        (Kind::ClaudeCode, Ok(None), None, Profile::ClaudeLive),
        (
            Kind::ClaudeCode,
            Err("Claude Code 2.1.10 is older".to_owned()),
            Some(true),
            Profile::ClaudeArtifact,
        ),
        (
            Kind::ClaudeRemote,
            Ok(None),
            Some(true),
            Profile::ClaudeArtifact,
        ),
        (Kind::Codex, Ok(None), None, Profile::CodexLive),
        (
            Kind::Codex,
            Err("not loaded".to_owned()),
            Some(true),
            Profile::CodexArtifact,
        ),
    ];
    for platform in [LINUX, WINDOWS] {
        for (kind, live, artifact, profile) in cases.clone() {
            let folders = Folders::new(&format!("set-{}", kind.name()));
            // Another harness's set, which setup must leave alone.
            let other = match kind.is_claude() {
                true => ".agents/skills",
                false => ".claude/skills",
            };
            let theirs = folders.root.join(other).join("golf-cad");
            fs::create_dir_all(&theirs).expect("another set");
            fs::write(theirs.join("SKILL.md"), "theirs").expect("another set's file");
            let reply = set_up(&folders, kind, platform, live, artifact);
            let at = format!("{}: {platform:?}", kind.name());
            assert_eq!(reply["complete"], true, "{at}: {reply:#}");
            assert_eq!(reply["profile"], profile.name(), "{at}");
            for folder in [".agents/skills", ".claude/skills"] {
                assert!(
                    !folders
                        .root
                        .join(folder)
                        .join(".golf-installed.json")
                        .exists()
                );
            }
            assert!(folders.root.join(".golf/pages/prepare.py").is_file());
            assert!(folders.root.join(".golf/pages/site.py").is_file());
            assert!(folders.root.join(".golf/pages/.golf-build.json").is_file());
            assert_eq!(
                fs::read_to_string(theirs.join("SKILL.md")).ok().as_deref(),
                Some("theirs"),
                "{at}"
            );
            assert_eq!(
                golf_guidance::files_in(&folders.root.join(other))
                    .expect("the other folder")
                    .len(),
                1,
                "{at}"
            );
            assert!(reply.get("read_first").is_none(), "{at}");
            assert!(
                reply["skills"]
                    .to_string()
                    .contains(&format!("golf-cad/sessions/{profile}.md")),
                "{at}"
            );
            let live_profile = matches!(profile, Profile::ClaudeLive | Profile::CodexLive);
            assert_eq!(reply.get("tell_user").is_some(), !live_profile, "{at}");

            // The table: its rows agree with the checks and the profile.
            let words = kind.words(platform.0 == "windows");
            let rows = table_rows(&reply);
            let row = |feature: &str| {
                let found = rows.iter().find(|(name, ..)| name.starts_with(feature));
                let (_, has, note) = found.unwrap_or_else(|| panic!("{at}: no row {feature}"));
                (has.as_str(), note.as_str())
            };
            assert_eq!(rows.len(), 4, "{at}: {rows:?}");
            assert_eq!(row("Runs golf scripts"), ("yes", ""), "{at}");
            let (live_has, live_note) = row("Live page");
            let live_check = reply["checks"]["live"]["result"].as_str();
            assert_eq!(live_has == "yes", live_check == Some("candidate"), "{at}");
            assert_eq!(live_has == "yes", live_profile, "{at}");
            if !live_profile {
                assert_eq!(live_has, "no", "{at}");
                assert!(
                    live_note.ends_with(words.live_from_here),
                    "{at}: {live_note}"
                );
                let why = match reply["checks"]["live"]["reason"].as_str() {
                    Some(reason) => reason,
                    None => words.no_live,
                };
                assert!(
                    live_note.to_lowercase().starts_with(&why.to_lowercase()),
                    "{at}: {live_note}"
                );
            }
            let (pages_has, _) = row(words.pages);
            let pages_check = reply["checks"]["artifact"]["result"].as_str();
            let expected = match (pages_check, kind) {
                (Some("passed"), _) => "yes",
                (Some("failed"), _) | (None, Kind::OpenaiChat) => "no",
                _ => "not checked",
            };
            assert_eq!(pages_has, expected, "{at}");
            assert_eq!(
                pages_has == "yes",
                matches!(profile, Profile::ClaudeArtifact | Profile::CodexArtifact),
                "{at}"
            );
            assert_eq!(
                row("golf runs outside the sandbox").0,
                "not checked",
                "{at}"
            );
            // Where golf should not be used, the warning is in front of the table.
            let table = reply["summary"].as_str().expect("the table");
            assert_eq!(
                table
                    .strip_prefix("**")
                    .and_then(|rest| rest.split_once("**\n\n"))
                    .map(|w| w.0),
                words.warning,
                "{at}"
            );
            assert!(
                reply["next"]
                    .as_str()
                    .is_some_and(|next| !next.contains("golf/SKILL.md")
                        && !next.contains("Read the plugin")
                        && !next.contains("read golf-cad/sessions/")
                        && !next.contains("read golf-pages/sessions/")),
                "{at}"
            );
            assert!(reply["skills"].to_string().contains("golf"), "{at}");
            let record = read_record(&folders.root)
                .expect("the project file")
                .expect("setup's record");
            assert_eq!(record.channel, "full");
            assert_eq!(record.harnesses[kind.name()].profile, profile.name());
            assert!(!folders.root.join("AGENTS.md").exists(), "{at}");
        }
    }
}

#[test]
fn setup_refreshes_page_build_record_and_leaves_other_project_files_alone() {
    let folders = Folders::new("page-build-refresh");
    let root = &folders.root;
    let user = root.join("pages/prepare.py");
    fs::create_dir_all(user.parent().expect("user folder")).expect("user folder made");
    fs::write(&user, "my own helper\n").expect("user helper");
    let first = set_up(&folders, Kind::Codex, LINUX, Ok(None), None);
    assert_eq!(first["complete"], true, "{first:#}");
    let pages = root.join(".golf/pages");
    let manifest = pages.join(".golf-build.json");
    let expected = fs::read_to_string(&manifest).expect("build record");
    let helper = fs::read_to_string(pages.join("prepare.py")).expect("page helper");
    fs::write(&manifest, "{\"build\":\"previous-build\"}\n").expect("previous build record");
    fs::write(pages.join("prepare.py"), "previous build's helper\n").expect("old page helper");
    let pairs = harness_env(Kind::Codex, &folders.cache, "first");
    let second = setup_once(
        &folders,
        &pairs,
        LINUX,
        &Args::default(),
        Ok(None),
        Ok(vec![]),
    );
    assert_eq!(second["complete"], true, "{second:#}");
    assert_eq!(
        fs::read_to_string(&manifest).expect("updated build"),
        expected
    );
    assert_eq!(
        fs::read_to_string(pages.join("prepare.py")).expect("page helper"),
        helper
    );
    assert_eq!(
        fs::read_to_string(root.join(".agents/retired-golf-skills/pages/prepare.py"))
            .expect("previous helper archived"),
        "previous build's helper\n"
    );
    assert_eq!(
        fs::read_to_string(&user).expect("user helper"),
        "my own helper\n"
    );
}

#[test]
fn setup_records_the_selected_profile_without_installing_project_skills() {
    let folders = Folders::new("init-plugin-links");
    let root = &folders.root;
    let pairs = harness_env(Kind::Codex, &folders.cache, "first");
    assert_eq!(current_profile(root, &environment(&pairs)), None);
    let done = set_up(&folders, Kind::Codex, LINUX, Ok(None), None);
    assert_eq!(done["profile"], "codex-live");
    assert_eq!(
        current_profile(root, &environment(&pairs)),
        Some(Profile::CodexLive)
    );
}

#[test]
fn explicitly_selected_remote_claude_checks_artifact_without_environment_or_consent() {
    let folders = Folders::new("remote-explicit");
    let pairs = harness_env(Kind::Other, &folders.cache, "");
    let once = |asked: Args| {
        setup_once(
            &folders,
            &pairs,
            LINUX,
            &asked,
            Ok(None),
            Ok(b"transfer".to_vec()),
        )
    };
    let waiting = once(args(Some("claude-remote"), &[]));
    assert_eq!(waiting["step"], "artifact", "{waiting:#}");
    assert_eq!(waiting["harness"], "claude-remote");
    assert_eq!(waiting["checks"]["artifact"]["result"], "waiting");
    assert!(waiting.get("publish").is_none());
    assert!(
        waiting["next"]
            .as_str()
            .expect("stage steps")
            .contains("golf page prepare --out")
    );
    assert!(waiting.get("tell_user").is_none());
    let recorded = once(Args {
        page: Some("https://claude.ai/artifact/stage".to_owned()),
        ..Args::default()
    });
    assert_eq!(recorded["profile"], "claude-artifact");
    let done = once(args(Some("claude-remote"), &[]));
    assert_eq!(done["complete"], true, "{done:#}");
    assert_eq!(done["profile"], "claude-artifact");
    assert_eq!(done["harness"], "claude-remote");
    assert_eq!(done["checks"]["artifact"]["result"], "passed");
    assert!(done.get("download_folder").is_none());
    assert!(
        done["next"]
            .as_str()
            .expect("next")
            .contains("Continue with the requested CAD task.")
    );
    let again = once(Args::default());
    assert_eq!(again["complete"], false, "{again:#}");
    assert_eq!(again["step"], "harness");
}

#[test]
fn remote_claude_artifact_failure_has_no_profile() {
    let folders = Folders::new("remote-failed");
    let pairs = harness_env(Kind::ClaudeRemote, &folders.cache, "remote");
    let waiting = setup_once(
        &folders,
        &pairs,
        LINUX,
        &Args::default(),
        Ok(None),
        Ok(vec![]),
    );
    assert_eq!(waiting["step"], "artifact", "{waiting:#}");
    let failed = setup_once(
        &folders,
        &pairs,
        LINUX,
        &args(None, &["artifact=failed"]),
        Ok(None),
        Ok(vec![]),
    );
    assert_eq!(failed["complete"], false, "{failed:#}");
    assert!(failed["profile"].is_null());
    assert_eq!(failed["checks"]["artifact"]["result"], "failed");
}

#[test]
fn unsupported_hosts_never_receive_a_profile() {
    let folders = Folders::new("unsupported-hosts");
    let pairs = harness_env(Kind::Other, &folders.cache, "first");
    for kind in [Kind::OpenaiChat, Kind::Other] {
        let reply = setup_once(
            &folders,
            &pairs,
            LINUX,
            &args(Some(kind.name()), &[]),
            Ok(None),
            Ok(vec![]),
        );
        assert_eq!(reply["complete"], false, "{reply:#}");
        assert!(reply["profile"].is_null(), "{reply:#}");
        assert!(
            reply["error"]
                .as_str()
                .is_some_and(|message| message.contains(if kind == Kind::OpenaiChat {
                    "ChatGPT Chat is not supported"
                } else {
                    "no supported page profile"
                })),
            "{reply:#}"
        );
    }
}

#[test]
fn context_without_a_detected_harness_has_no_profile() {
    let folders = Folders::new("context-unknown");
    let empty = Pairs::new();
    assert_eq!(
        context(&folders.root, &environment(&empty)),
        json!({"harness": null, "profile": null})
    );
    let done = set_up(&folders, Kind::Codex, LINUX, Ok(None), None);
    assert_eq!(done["complete"], true, "{done:#}");
    assert_eq!(
        context(&folders.root, &environment(&empty))["profile"],
        Value::Null
    );
}

#[test]
fn context_without_completed_setup_has_no_profile() {
    let folders = Folders::new("context-unfinished");
    let pairs = harness_env(Kind::ClaudeCode, &folders.cache, "first");
    let env = environment(&pairs);
    assert_eq!(context(&folders.root, &env)["harness"], "claude-code");
    assert_eq!(context(&folders.root, &env)["profile"], Value::Null);
    let unfinished = State {
        harness: Kind::ClaudeCode.name().to_owned(),
        session: session(Kind::ClaudeCode, &env),
        golf: env!("CARGO_PKG_VERSION").to_owned(),
        env: probed_env(&env),
        profile: Some(Profile::ClaudeLive.name().to_owned()),
        complete: false,
        ..State::default()
    };
    save(
        &state_file(&folders.cache, &folders.root, Kind::ClaudeCode),
        &unfinished,
    )
    .expect("save unfinished setup");
    assert_eq!(context(&folders.root, &env)["profile"], Value::Null);
    assert_eq!(current_profile(&folders.root, &env), None);
}

#[test]
fn context_reports_only_the_current_harness_completed_session_profile() {
    let folders = Folders::new("context-completed");
    let done = set_up(&folders, Kind::ClaudeCode, LINUX, Ok(None), None);
    assert_eq!(done["complete"], true, "{done:#}");
    let pairs = harness_env(Kind::ClaudeCode, &folders.cache, "first");
    assert_eq!(
        context(&folders.root, &environment(&pairs))["profile"],
        done["profile"]
    );
    let later = harness_env(Kind::ClaudeCode, &folders.cache, "second");
    assert_eq!(
        current_profile(&folders.root, &environment(&pairs)),
        Some(Profile::ClaudeLive)
    );
    assert_eq!(current_profile(&folders.root, &environment(&later)), None);
    assert_eq!(
        context(&folders.root, &environment(&later))["profile"],
        Value::Null
    );
}

#[test]
fn context_never_uses_another_harness_completed_profile() {
    let folders = Folders::new("context-other-harness");
    let done = set_up(&folders, Kind::Codex, LINUX, Ok(None), None);
    assert_eq!(done["complete"], true, "{done:#}");
    let claude = harness_env(Kind::ClaudeCode, &folders.cache, "first");
    let env = environment(&claude);
    assert_eq!(context(&folders.root, &env)["harness"], "claude-code");
    assert_eq!(context(&folders.root, &env)["profile"], Value::Null);
    let mut ambiguous = claude.clone();
    ambiguous.push(("CODEX_THREAD_ID", "first".to_owned()));
    assert_eq!(
        context(&folders.root, &environment(&ambiguous))["harness"],
        Value::Null
    );
    assert_eq!(
        context(&folders.root, &environment(&ambiguous))["profile"],
        Value::Null
    );
}

#[test]
fn the_table_says_not_checked_where_golf_could_not_finish_the_live_check() {
    let folders = Folders::new("table-unchecked");
    let reason =
        "reading Claude Code's version: neither CLAUDE_CODE_EXECPATH nor CLAUDE_PID is set";
    let done = set_up(
        &folders,
        Kind::ClaudeCode,
        LINUX,
        Err(format!("unchecked:{reason}")),
        Some(true),
    );
    assert_eq!(done["profile"], "claude-artifact", "{done:#}");
    let rows = table_rows(&done);
    assert_eq!(
        rows[1],
        (
            "Live page (what you do on it starts the agent's next turn)".to_owned(),
            "not checked".to_owned(),
            "Reading Claude Code's version: neither CLAUDE_CODE_EXECPATH nor CLAUDE_PID is set. \
             Once this is fixed, ask for `golf setup --redo` to try the live page again."
                .to_owned()
        )
    );
    assert_eq!(
        (rows[2].0.as_str(), rows[2].1.as_str()),
        ("Artifact pages", "yes")
    );
    // The same session again gets the same table.
    let pairs = harness_env(Kind::ClaudeCode, &folders.cache, "first");
    let again = setup_once(
        &folders,
        &pairs,
        LINUX,
        &Args::default(),
        Err("the live check must not run again".to_owned()),
        Err("the run check must not run again".to_owned()),
    );
    assert_eq!(again["summary"], done["summary"], "{again:#}");
}

#[test]
fn setup_again_in_the_same_session_points_to_the_skills() {
    let folders = Folders::new("again");
    let first = set_up(&folders, Kind::Codex, LINUX, Ok(None), None);
    assert!(first["installed"].as_array().is_some_and(|i| !i.is_empty()));
    let pairs = harness_env(Kind::Codex, &folders.cache, "first");
    let again = setup_once(
        &folders,
        &pairs,
        LINUX,
        &Args::default(),
        Err("the live check must not run again".to_owned()),
        Err("the run check must not run again".to_owned()),
    );
    assert_eq!(again["complete"], true);
    assert_eq!(again["profile"], "codex-live");
    let project = Project::new(&folders.root).read().expect("local project");
    assert!(!hosted_codex_setup(
        &folders.root,
        &environment(&pairs),
        &project
    ));
    assert!(again.get("installed").is_none());
    assert!(
        again["next"]
            .as_str()
            .is_some_and(|n| n.contains("Continue with the requested CAD task."))
    );
}

#[test]
fn results_another_golf_measured_are_measured_again_in_the_same_session() {
    let folders = Folders::new("older-results");
    let done = set_up(
        &folders,
        Kind::Codex,
        LINUX,
        Err("Codex 0.170.0 is not a version golf's wake route was tested with".to_owned()),
        Some(true),
    );
    assert_eq!(done["profile"], "codex-artifact", "{done:#}");
    let project = Project::new(&folders.root).read().expect("hosted project");
    for (kind, hosted) in [(Kind::Codex, true), (Kind::ClaudeCode, false)] {
        let pairs = harness_env(kind, &folders.cache, "first");
        assert_eq!(
            hosted_codex_setup(&folders.root, &environment(&pairs), &project),
            hosted
        );
    }
    // As an earlier golf left them: its results, and its skills in the folder.
    let file = state_file(&folders.cache, &folders.root, Kind::Codex);
    let mut state = load(&file).expect("the results");
    assert!(state.complete);
    state.golf = "0.1.0-rc.23".to_owned();
    save(&file, &state).expect("an older golf's results");
    assert!(folders.root.join(".golf/pages/.golf-build.json").is_file());

    // The same session after an upgrade: the live check runs again, and now passes.
    let pairs = harness_env(Kind::Codex, &folders.cache, "first");
    let upgraded = setup_once(
        &folders,
        &pairs,
        LINUX,
        &Args::default(),
        Ok(None),
        Ok(b"transfer".to_vec()),
    );
    assert_eq!(upgraded["profile"], "codex-live", "{upgraded:#}");
    assert_eq!(upgraded["checks"]["live"], json!({"result": "candidate"}));
    // What the agent showed, the artifact check, is kept.
    assert_eq!(upgraded["checks"]["artifact"]["result"], "passed");

    // With the same profile after the upgrade, setup says the skills were installed again.
    let folders = Folders::new("older-skills");
    set_up(&folders, Kind::Codex, LINUX, Ok(None), None);
    let file = state_file(&folders.cache, &folders.root, Kind::Codex);
    let mut state = load(&file).expect("the results");
    state.golf = "0.1.0-rc.23".to_owned();
    save(&file, &state).expect("an older golf's results");
    let pairs = harness_env(Kind::Codex, &folders.cache, "first");
    let again = setup_once(
        &folders,
        &pairs,
        LINUX,
        &Args::default(),
        Ok(None),
        Ok(b"transfer".to_vec()),
    );
    assert_eq!(again["profile"], "codex-live", "{again:#}");
    assert_eq!(again["installed"], json!([]));
    assert!(again.get("read_first").is_none(), "{again:#}");
    assert!(
        again["skills"]
            .to_string()
            .contains("golf-cad/sessions/codex-live.md"),
        "{again:#}"
    );
}

#[test]
fn a_new_session_runs_the_probes_again_but_not_the_demonstrations() {
    let folders = Folders::new("session");
    let first = set_up(
        &folders,
        Kind::ClaudeCode,
        LINUX,
        Err("older".to_owned()),
        Some(true),
    );
    assert_eq!(first["profile"], "claude-artifact");
    let pairs = harness_env(Kind::ClaudeCode, &folders.cache, "second");
    let second = setup_once(
        &folders,
        &pairs,
        LINUX,
        &Args::default(),
        Ok(None),
        Ok(b"transfer".to_vec()),
    );
    assert_eq!(second["complete"], true, "{second:#}");
    assert_eq!(second["profile"], "claude-live", "{second:#}");
    assert!(second["checks"].get("artifact").is_none());
    assert!(
        !folders
            .root
            .join(".claude/skills/.golf-installed.json")
            .exists()
    );
}

#[test]
fn a_live_page_that_fails_moves_claude_and_codex_to_the_artifact_check() {
    let folders = Folders::new("live-failed");
    set_up(&folders, Kind::ClaudeCode, LINUX, Ok(None), None);
    let pairs = harness_env(Kind::ClaudeCode, &folders.cache, "first");
    let moved = setup_once(
        &folders,
        &pairs,
        LINUX,
        &args(None, &["live=failed"]),
        Ok(None),
        Ok(b"transfer".to_vec()),
    );
    assert_eq!(moved["step"], "artifact", "{moved:#}");
    let folders = Folders::new("live-failed-codex");
    set_up(&folders, Kind::Codex, LINUX, Ok(None), None);
    let pairs = harness_env(Kind::Codex, &folders.cache, "first");
    let moved = setup_once(
        &folders,
        &pairs,
        LINUX,
        &args(None, &["live=failed"]),
        Ok(None),
        Ok(b"transfer".to_vec()),
    );
    assert_eq!(moved["step"], "artifact", "{moved:#}");
    assert!(
        moved["next"]
            .as_str()
            .is_some_and(|n| n.contains("get_site"))
    );
    assert!(
        moved["ask_user"]
            .as_str()
            .is_some_and(|t| t.contains("what name would you like for it"))
    );
    let failed = setup_once(
        &folders,
        &pairs,
        LINUX,
        &args(None, &["artifact=failed"]),
        Ok(None),
        Ok(b"transfer".to_vec()),
    );
    assert_eq!(failed["complete"], false, "{failed:#}");
    assert!(failed["profile"].is_null());
    assert!(
        !folders
            .root
            .join(".agents/skills/codex-live-golf-cad/live.md")
            .exists()
    );
}

/// Setup with golf's own live check, in the environment `pairs`.
fn setup_probing(folders: &Folders, pairs: &Pairs, checks: &[&str]) -> Value {
    let env = environment(pairs);
    let mut runs = |_: &Path| Ok(b"transfer".to_vec());
    let mut setup = Setup {
        root: &folders.root,
        exe: Path::new("/golf"),
        env: &env,
        cache: folders.cache.clone(),
        platform: LINUX,
        run_probe: &mut runs,
        runtime: None,
        live_probe: None,
    };
    let mut args = args(None, checks);
    if args.checks.is_empty() {
        args.checks.push("diagnostic".to_owned());
    }
    run(&mut setup, &args)
}

/// Setup in a Codex thread with golf's own live check, against the app server daemon in `home`.
#[cfg(target_os = "linux")]
fn setup_in_codex(folders: &Folders, home: &Path, checks: &[&str]) -> Value {
    let mut pairs = harness_env(Kind::Codex, &folders.cache, "thread-1");
    pairs.push(("CODEX_HOME", home.display().to_string()));
    setup_probing(folders, &pairs, checks)
}

#[test]
fn a_live_check_golf_could_not_finish_is_said_at_once_and_at_the_end() {
    let folders = Folders::new("unchecked");
    let reason = "reading Claude Code's version: CLAUDE_CODE_EXECPATH is not set";
    let live = || Err(format!("unchecked:{reason}"));
    let pairs = harness_env(Kind::ClaudeCode, &folders.cache, "first");
    let step = setup_once(
        &folders,
        &pairs,
        WINDOWS,
        &Args::default(),
        live(),
        Ok(b"transfer".to_vec()),
    );
    assert_eq!(step["step"], "artifact", "{step:#}");
    assert_eq!(step["checks"]["live"]["result"], "unchecked");
    assert_eq!(step["checks"]["live"]["reason"], reason);
    assert_eq!(
        step["tell_user"],
        format!(
            "I could not check whether the live page works in this session: {reason}. golf could \
             not finish that check, so this session may be able to have the live page. I'll check \
             next whether I can publish pages for you instead."
        )
    );
    assert!(
        step["next"]
            .as_str()
            .is_some_and(|next| next.starts_with("First tell the user what tell_user says. "))
    );
    // The step shown again does not repeat the words.
    let again = setup_once(
        &folders,
        &pairs,
        WINDOWS,
        &Args::default(),
        live(),
        Ok(b"transfer".to_vec()),
    );
    assert_eq!(again["step"], "artifact");
    assert!(again.get("tell_user").is_none(), "{again:#}");
    let done = setup_once(
        &folders,
        &pairs,
        WINDOWS,
        &Args {
            page: Some("https://claude.ai/artifact/unchecked".to_owned()),
            ..Args::default()
        },
        live(),
        Ok(b"transfer".to_vec()),
    );
    assert_eq!(done["profile"], "claude-artifact", "{done:#}");
    let done = setup_once(
        &folders,
        &pairs,
        WINDOWS,
        &Args::default(),
        live(),
        Ok(b"transfer".to_vec()),
    );
    assert_eq!(done["checks"]["live"]["result"], "unchecked");
    let told = done["tell_user"].as_str().expect("words for the user");
    assert!(
        told.contains(&format!(
            "I could not check whether the live page works in this session: {reason}."
        )) && told.contains("may be able to have the live page")
            && told.contains("golf setup --redo")
            && !told.contains("I can't connect"),
        "{told}"
    );

    // A session that lacks what the page needs is told that, and only at the end.
    let folders = Folders::new("lacking");
    let pairs = harness_env(Kind::ClaudeCode, &folders.cache, "first");
    let step = setup_once(
        &folders,
        &pairs,
        LINUX,
        &Args::default(),
        Err("Claude Code 2.1.10 is older".to_owned()),
        Ok(b"transfer".to_vec()),
    );
    assert_eq!(step["checks"]["live"]["result"], "failed");
    assert!(step.get("tell_user").is_none(), "{step:#}");
    let done = set_up(
        &folders,
        Kind::ClaudeCode,
        LINUX,
        Err("Claude Code 2.1.10 is older".to_owned()),
        Some(true),
    );
    assert!(done["tell_user"].as_str().is_some_and(|told| {
        told.contains("I can't connect the live page to this session: Claude Code 2.1.10 is older.")
    }));
}

#[test]
fn claude_code_with_no_binary_to_ask_is_unchecked_and_print_mode_has_no_live_page() {
    // As the Claude desktop app's Code tab sets them, with no process golf can read.
    let desktop = |folders: &Folders, pid: Option<&str>| {
        let mut pairs: Pairs = vec![
            ("GOLF_SETUP_CACHE", folders.cache.display().to_string()),
            ("CLAUDE_CODE_SESSION_ID", "desktop".to_owned()),
            ("CLAUDE_CODE_ENTRYPOINT", "claude-desktop".to_owned()),
        ];
        pairs.extend(pid.map(|pid| ("CLAUDE_PID", pid.to_owned())));
        pairs
    };
    let folders = Folders::new("desktop-no-pid");
    let reply = setup_probing(&folders, &desktop(&folders, None), &[]);
    assert_eq!(reply["checks"]["live"]["result"], "unchecked", "{reply:#}");
    assert_eq!(
        reply["checks"]["live"]["reason"],
        "reading Claude Code's version: neither CLAUDE_CODE_EXECPATH nor CLAUDE_PID is set"
    );
    assert!(
        reply["tell_user"]
            .as_str()
            .is_some_and(|told| told.contains("I could not check whether the live page works"))
    );
    assert!(
        !claude::settings_file(&folders.root).exists(),
        "no hook is written for a version golf could not read"
    );

    // A process that is not there: the lookup failed, which is not a missing capability.
    let folders = Folders::new("desktop-gone");
    let reply = setup_probing(&folders, &desktop(&folders, Some("4294967295")), &[]);
    assert_eq!(reply["checks"]["live"]["result"], "unchecked", "{reply:#}");
    assert!(
        reply["checks"]["live"]["reason"].as_str().is_some_and(
            |reason| reason.contains("the executable of the CLAUDE_PID process (4294967295)")
        )
    );

    // Print or SDK mode: no session waits, whatever the version.
    let folders = Folders::new("sdk");
    let mut pairs = desktop(&folders, None);
    pairs[2].1 = "sdk-cli".to_owned();
    let reply = setup_probing(&folders, &pairs, &[]);
    assert_eq!(reply["checks"]["live"]["result"], "failed", "{reply:#}");
    assert!(
        reply["checks"]["live"]["reason"]
            .as_str()
            .is_some_and(|reason| reason.contains("print or SDK mode"))
    );
    assert!(reply.get("tell_user").is_none());
}

#[test]
fn what_the_live_check_read_is_kept_with_the_check() {
    let folders = Folders::new("found");
    let pairs = harness_env(Kind::ClaudeCode, &folders.cache, "first");
    let env = environment(&pairs);
    let mut runs = |_: &Path| Ok(b"transfer".to_vec());
    let probe = |_: Kind| {
        Ok(LiveFound {
            found: BTreeMap::from([
                ("claude_code_version".to_owned(), "2.1.295".to_owned()),
                (
                    "claude_code_binary_from".to_owned(),
                    claude::FROM_PROCESS.to_owned(),
                ),
            ]),
            ..LiveFound::default()
        })
    };
    let mut setup = Setup {
        root: &folders.root,
        exe: Path::new("/golf"),
        env: &env,
        cache: folders.cache.clone(),
        platform: WINDOWS,
        run_probe: &mut runs,
        runtime: None,
        live_probe: Some(&probe),
    };
    let reply = run(
        &mut setup,
        &Args {
            checks: vec!["diagnostic".to_owned()],
            ..Args::default()
        },
    );
    assert_eq!(reply["profile"], "claude-live", "{reply:#}");
    assert_eq!(
        reply["checks"]["live"]["found"],
        json!({"claude_code_version": "2.1.295",
            "claude_code_binary_from": "the CLAUDE_PID process"})
    );
    // The fake environment has no CLAUDE_PID, so no process gives the folder.
    let notes = reply["notes"].to_string();
    assert!(notes.contains("golf could not read Claude Code's process folder"));
    assert!(notes.contains("cannot confirm that Claude Code reads hooks there"));
    assert!(notes.contains("whether a sandbox is on"));
}

#[cfg(target_os = "linux")]
#[test]
fn a_codex_version_golf_was_not_tested_with_is_an_advisory_not_a_failure() {
    use crate::live::codex::tests::sockets;

    let folders = Folders::new("codex-newer");
    let home = sockets::home("setup-newer");
    let daemon = sockets::fake_daemon(&home, "0.170.0", vec!["idle"]);
    let reply = setup_in_codex(&folders, &home, &[]);
    daemon.join().expect("the fake daemon ends");
    assert_eq!(reply["profile"], "codex-live", "{reply:#}");
    assert_eq!(reply["checks"]["live"]["result"], "candidate");
    let advisory = "golf has not been tested with Codex 0.170.0 (it was tested with 0.169.x); the \
                    live page passed its checks here.";
    assert_eq!(reply["advisory"], advisory);
    assert_eq!(reply["checks"]["live"]["advisory"], advisory);
    // The table's live row repeats it.
    let rows = table_rows(&reply);
    let (_, has, note) = &rows[1];
    assert_eq!(has, "yes");
    assert!(note.ends_with(advisory), "{note}");
    // The same session again: the advisory is kept with the check.
    let again = setup_in_codex(&folders, &home, &[]);
    assert_eq!(again["advisory"], advisory, "{again:#}");
    fs::remove_dir_all(home).expect("remove the fake home");

    // A tested version says nothing.
    let folders = Folders::new("codex-tested");
    let home = sockets::home("setup-tested");
    let daemon = sockets::fake_daemon(&home, "0.169.1", vec!["idle"]);
    let reply = setup_in_codex(&folders, &home, &[]);
    daemon.join().expect("the fake daemon ends");
    assert_eq!(reply["profile"], "codex-live", "{reply:#}");
    assert!(reply.get("advisory").is_none());
    fs::remove_dir_all(home).expect("remove the fake home");
}

#[cfg(target_os = "linux")]
#[test]
fn a_codex_probe_that_fails_gives_the_fallback_with_the_probes_reason() {
    use crate::live::codex::tests::sockets;

    let folders = Folders::new("codex-newer-failed");
    let home = sockets::home("setup-newer-failed");
    let daemon = sockets::fake_daemon(&home, "0.170.0", vec!["notLoaded"]);
    let reply = setup_in_codex(&folders, &home, &[]);
    daemon.join().expect("the fake daemon ends");
    assert_eq!(reply["step"], "artifact", "{reply:#}");
    assert_eq!(reply["checks"]["live"]["result"], "failed");
    let fallback = setup_in_codex(&folders, &home, &["artifact=failed"]);
    assert_eq!(fallback["complete"], false, "{fallback:#}");
    assert!(fallback["profile"].is_null());
    assert!(fallback.get("advisory").is_none());
    let said = fallback["checks"]["live"]["reason"]
        .as_str()
        .expect("the reason");
    assert!(said.contains("notLoaded"), "{said}");
    assert!(
        !said.contains("0.170.0") && !said.contains("tested"),
        "{said}"
    );
    fs::remove_dir_all(home).expect("remove the fake home");
}

/// What the table and `tell_user` say for a Codex session golf takes to run on a remote workspace.
const IN_THE_CLOUD: &str = "golf takes this session's commands to run on a computer in the cloud, \
                            as in ChatGPT Cowork, and not on yours: your browser cannot open a \
                            live page on that computer.";
const OPEN_CODEX: &str = "For the live page, open Codex in the desktop app or the CLI on your own \
                          computer, and run /design-once again there: what setup installed here \
                          is not on it. With Codex the live page needs Linux; on Windows, use \
                          Claude Code.";

/// Checks the final reply of a Codex session golf takes to run on a remote workspace.
fn sent_to_the_users_computer(done: &Value) {
    assert_eq!(done["profile"], "codex-artifact", "{done:#}");
    let rows = table_rows(done);
    let row = |feature: &str| {
        let found = rows.iter().find(|(name, ..)| name.starts_with(feature));
        let (_, has, note) = found.unwrap_or_else(|| panic!("no row {feature}: {rows:?}"));
        (has.as_str(), note.as_str())
    };
    assert_eq!(
        row("Live page"),
        ("no", format!("{IN_THE_CLOUD} {OPEN_CODEX}").as_str())
    );
    assert_eq!(row("Site pages").0, "yes");
    let told = done["tell_user"].as_str().expect("what to tell the user");
    assert!(
        told.contains(&format!(
            "I can't connect the live page to this session: {IN_THE_CLOUD}"
        )),
        "{told}"
    );
    assert!(told.ends_with(OPEN_CODEX), "{told}");
    // The reason for the agent is not what the user reads.
    assert!(!told.contains("the user's browser"), "{told}");
}

#[cfg(target_os = "linux")]
#[test]
fn a_codex_session_on_a_remote_workspace_gets_site_pages_and_is_sent_to_the_users_computer() {
    // As ChatGPT Cowork: Codex's thread variable, and no Codex folder on the machine.
    let folders = Folders::new("codex-remote");
    let home = folders.root.with_file_name("no-codex-here");
    let mut pairs = harness_env(Kind::Codex, &folders.cache, "thread-1");
    pairs.push(("CODEX_HOME", home.display().to_string()));
    let reply = setup_probing(&folders, &pairs, &[]);
    assert_eq!(reply["step"], "artifact", "{reply:#}");
    assert_eq!(
        reply["checks"]["live"],
        json!({"result": "failed", "reason": harness::remote_workspace(&home),
            "found": {"remote_workspace": "Codex has no folder on this machine"}})
    );
    let next = reply["next"].as_str().expect("the steps");
    assert!(!next.contains("live=remote"), "{next}");

    let report = format!("artifact={}", page_script(&folders).1);
    sent_to_the_users_computer(&setup_probing(&folders, &pairs, &[&report]));
}

#[test]
fn the_agent_reports_a_remote_workspace_that_golf_did_not_find() {
    // A workspace that has a Codex folder with no socket in it: the probe's own reason.
    let folders = Folders::new("codex-reported");
    let pairs = harness_env(Kind::Codex, &folders.cache, "thread-1");
    let no_route = "no route to this Codex thread";
    let once = |checks: &[&str]| {
        setup_once(
            &folders,
            &pairs,
            LINUX,
            &args(None, checks),
            Err(no_route.to_owned()),
            Ok(b"transfer".to_vec()),
        )
    };
    let asked = once(&[]);
    assert_eq!(asked["step"], "artifact", "{asked:#}");
    assert_eq!(asked["checks"]["live"]["reason"], no_route);
    let next = asked["next"].as_str().expect("the steps");
    assert!(
        next.starts_with(
            "If you are Codex in ChatGPT (Cowork, also called Work Mode), where your commands \
             run on a remote workspace and not on the user's computer, run golf setup --check \
             live=remote now, and go on from what it prints. "
        ),
        "{next}"
    );

    assert!(!reported_remote(&folders.root, &environment(&pairs)));
    let reported = once(&["live=remote"]);
    // The Site waits for approval, and the live commands already know.
    assert_eq!(reported["complete"], false, "{reported:#}");
    assert!(reported_remote(&folders.root, &environment(&pairs)));
    let mut moved = pairs.clone();
    moved.push(("CODEX_HOME", "/another".to_owned()));
    assert!(!reported_remote(&folders.root, &environment(&moved)));
    let record = Project::new(&folders.root).read().expect("project");
    assert!(hosted_codex_setup(
        &folders.root,
        &environment(&pairs),
        &record
    ));
    assert_eq!(reported["step"], "artifact", "{reported:#}");
    assert_eq!(reported["checks"]["live"]["result"], "failed");
    assert_eq!(
        reported["checks"]["live"]["found"],
        json!({"remote_workspace": "the agent reported it"})
    );
    let next = reported["next"].as_str().expect("the steps");
    assert!(!next.contains("live=remote"), "{next}");
    let report = format!("artifact={}", page_script(&folders).1);
    sent_to_the_users_computer(&once(&[&report]));

    // Only Codex has such a workspace: Claude's has its own harness.
    let folders = Folders::new("claude-not-remote");
    let pairs = harness_env(Kind::ClaudeCode, &folders.cache, "first");
    let claude = |checks: &[&str]| {
        setup_once(
            &folders,
            &pairs,
            LINUX,
            &args(None, checks),
            Err("an old version".to_owned()),
            Ok(b"transfer".to_vec()),
        )
    };
    let step = claude(&[]);
    assert_eq!(step["step"], "artifact", "{step:#}");
    assert!(
        !step["next"]
            .as_str()
            .expect("the steps")
            .contains("live=remote")
    );
    let refused = claude(&["live=remote"]);
    assert!(
        refused["error"]
            .as_str()
            .is_some_and(|error| error.contains("is not a check result claude-code takes")),
        "{refused:#}"
    );
}

#[test]
fn setup_page_records_without_checks_and_returns_acknowledgement() {
    let folders = Folders::new("page");
    let pairs = harness_env(Kind::ClaudeRemote, &folders.cache, "after-reset");
    let page = "https://claude.ai/artifact/session-page";
    let reply = setup_once(
        &folders,
        &pairs,
        LINUX,
        &Args {
            page: Some(page.to_owned()),
            checks: vec!["diagnostic".to_owned()],
            ..Args::default()
        },
        Ok(None),
        Err("run check must not run".to_owned()),
    );

    assert_eq!(reply["profile"], "claude-artifact", "{reply:#}");
    assert!(reply.get("publish").is_none(), "{reply:#}");
    assert!(reply.get("checks").is_none(), "{reply:#}");
    assert!(
        reply["acknowledgement"]["read"]
            .as_str()
            .expect("ack instructions")
            .contains("golf_context/runtime")
    );
    assert_eq!(
        reply["page"]["next"], "write",
        "the first record returns a full send"
    );
    assert!(
        reply["page"]["write"].is_array(),
        "the first record returns write tool inputs"
    );
    assert!(!folders.root.join(".golf/live/setup-check").exists());
    assert!(!folders.root.join(".golf/pages").exists());
    assert!(!state_file(&folders.cache, &folders.root, Kind::ClaudeRemote).exists());
    let artifact_page = crate::page::recorded_page(&Project::new(&folders.root))
        .expect("page state")
        .expect("recorded artifact page");
    assert_eq!(artifact_page.url, page);
    assert_eq!(artifact_page.audience, crate::project::Audience::Private);
}

#[test]
fn plain_setup_does_not_probe_or_install_a_stop_hook() {
    let folders = Folders::new("plain-hook");
    let pairs = harness_env(Kind::ClaudeCode, &folders.cache, "first");
    let env = environment(&pairs);
    let mut run_probe = |_: &Path| -> Result<Vec<u8>, RunCheckError> {
        panic!("plain setup must not run diagnostics")
    };
    let live_probe = |_: Kind| -> Result<LiveFound, LiveCheckError> {
        panic!("plain setup must not probe the wake route")
    };
    let mut setup = Setup {
        root: &folders.root,
        exe: Path::new("/golf"),
        env: &env,
        cache: folders.cache.clone(),
        platform: LINUX,
        run_probe: &mut run_probe,
        runtime: None,
        live_probe: Some(&live_probe),
    };
    let reply = run(&mut setup, &Args::default());
    assert_eq!(reply["step"], "artifact", "{reply:#}");
    assert!(
        reply["next"]
            .as_str()
            .expect("stage instructions")
            .contains("golf page prepare --out")
    );
    assert!(!folders.root.join(".claude/settings.json").exists());
    assert!(!folders.root.join(".golf/live/setup-check").exists());
}

#[test]
fn setup_page_uses_the_same_audience_and_session_guards_as_page_record() {
    let folders = Folders::new("page-guards");
    let pairs = harness_env(Kind::ClaudeRemote, &folders.cache, "first");
    let url = "https://claude.ai/artifact/shared";
    let run_page = |confirmed_by_user, replace_other_session| {
        setup_once(
            &folders,
            &pairs,
            LINUX,
            &Args {
                page: Some(url.to_owned()),
                audience: Some(page::AudienceArg::Org),
                confirmed_by_user,
                replace_other_session,
                ..Args::default()
            },
            Ok(None),
            Err("run check must not run".to_owned()),
        )
    };
    assert!(
        run_page(false, false)["error"]
            .as_str()
            .expect("shared audience refusal")
            .contains("--confirmed-by-user")
    );
    let project = Project::new(&folders.root);
    crate::page::record_guarded_env(
        &project,
        crate::page::RecordOptions {
            url: "https://claude.ai/artifact/earlier",
            slug: None,
            audience: crate::project::Audience::Private,
            title: None,
            confirmed_by_user: false,
            replace_other_session: false,
        },
        &|_| Some("different-session".to_owned()),
    )
    .expect("record another session");
    assert!(
        run_page(true, false)["error"]
            .as_str()
            .expect("session refusal")
            .contains("--replace-other-session")
    );
    let accepted = run_page(true, true);
    assert_eq!(accepted["artifact_page"]["audience"], "org");
    assert_eq!(accepted["artifact_page"]["url"], url);
    assert!(accepted["acknowledgement"]["read"].as_str().is_some());
    assert!(accepted.get("checks").is_none());
}

#[test]
fn setup_without_page_is_unchanged() {
    let folders = Folders::new("no-page");
    let pairs = harness_env(Kind::ClaudeRemote, &folders.cache, "first");
    let reply = setup_once(
        &folders,
        &pairs,
        LINUX,
        &Args::default(),
        Ok(None),
        Ok(b"transfer".to_vec()),
    );

    assert_eq!(reply["step"], "artifact", "{reply:#}");
    assert!(reply.get("publish").is_none(), "{reply:#}");
    assert_eq!(reply["checks"]["artifact"]["result"], "waiting");
    assert!(
        reply["next"]
            .as_str()
            .expect("stage steps")
            .contains("golf page prepare --out")
    );
    assert!(
        crate::page::recorded_page(&Project::new(&folders.root))
            .expect("page state")
            .is_none()
    );
}

#[test]
fn setup_again_while_the_artifact_check_waits_shows_the_same_page() {
    let folders = Folders::new("same-page");
    let pairs = harness_env(Kind::ClaudeRemote, &folders.cache, "first");
    let once = || {
        setup_once(
            &folders,
            &pairs,
            LINUX,
            &Args::default(),
            Ok(None),
            Ok(b"transfer".to_vec()),
        )
    };
    let first = once();
    let second = once();
    assert_eq!(second["step"], "artifact");
    assert_eq!(second["next"], first["next"]);
    assert!(first.get("publish").is_none());
    assert!(!folders.root.join(".golf/live/setup-check").exists());
}

#[test]
fn only_the_script_read_back_passes_the_site_check() {
    let folders = Folders::new("read-back");
    let pairs = harness_env(Kind::Codex, &folders.cache, "first");
    let report = |text: String| {
        setup_once(
            &folders,
            &pairs,
            LINUX,
            &args(None, &[&format!("artifact={text}")]),
            Err("no live route".to_owned()),
            Ok(b"transfer".to_vec()),
        )
    };
    let waiting = report(String::new());
    assert!(waiting.get("error").is_some(), "no page waits yet");
    setup_once(
        &folders,
        &pairs,
        LINUX,
        &Args::default(),
        Err("no live route".to_owned()),
        Ok(b"transfer".to_vec()),
    );
    let (script, text) = page_script(&folders);
    let index = fs::read_to_string(folders.root.join(".golf/live/setup-check/index.html"))
        .expect("the page");
    assert!(index.contains(&script));
    // The page names its script, and a sign-in page repeats the address: neither shows the file.
    let sign_in = format!("Sign in required to view https://x.chatgpt.site/{script}");
    let folded = index.replace(
        &format!("<script src=\"{script}\"></script>"),
        &format!("<script>{text}</script>"),
    );
    assert_ne!(folded, index);
    // A page, with the script folded in or not, is refused without using a try.
    for page in [index, folded] {
        let reply = report(page);
        assert!(
            reply["error"]
                .as_str()
                .is_some_and(|e| e.contains("that is a page")),
            "{reply:#}"
        );
    }
    for left in [2, 1] {
        let reply = report(sign_in.clone());
        assert!(
            reply["error"]
                .as_str()
                .is_some_and(|e| e.contains(&script) && e.contains(&format!("{left} tries"))),
            "{reply:#}"
        );
    }
    // As a shell that drops the inner quotes passes it.
    let passed = report(text.replace('"', ""));
    assert_eq!(passed["profile"], "codex-artifact", "{passed:#}");
}

#[test]
fn failed_is_taken_in_any_case_and_a_deleted_site_page_is_written_again() {
    let folders = Folders::new("failed-case");
    let pairs = harness_env(Kind::Codex, &folders.cache, "first");
    let once = |checks: &[&str]| {
        setup_once(
            &folders,
            &pairs,
            LINUX,
            &args(None, checks),
            Err("no live route".to_owned()),
            Ok(b"transfer".to_vec()),
        )
    };
    let first = once(&[]);
    let script = page_script(&folders).0;
    fs::remove_dir_all(folders.root.join(".golf/live")).expect("remove local host directory");
    let refused = once(&["artifact=anything"]);
    assert!(
        refused["error"]
            .as_str()
            .is_some_and(|e| e.contains("no artifact check page waits")),
        "{refused:#}"
    );
    let second = once(&[]);
    assert_eq!(second["step"], "artifact");
    assert_ne!(page_script(&folders).0, script);
    assert_ne!(second["publish"], first["publish"]);
    let failed = once(&["artifact= Failed "]);
    assert_eq!(failed["complete"], false, "{failed:#}");
    assert!(failed["profile"].is_null());
    assert!(
        failed["error"]
            .to_string()
            .contains("Artifact page check failed")
    );
}

#[test]
fn a_reported_artifact_failure_is_kept_without_redo() {
    let folders = Folders::new("kept-failure");
    let pairs = harness_env(Kind::ClaudeRemote, &folders.cache, "first");
    let once = |args: Args| {
        setup_once(
            &folders,
            &pairs,
            LINUX,
            &args,
            Ok(None),
            Ok(b"transfer".to_vec()),
        )
    };
    assert_eq!(once(Args::default())["step"], "artifact");
    let failed = once(args(None, &["artifact=failed"]));
    assert_eq!(failed["complete"], false);
    assert_eq!(failed["checks"]["artifact"]["reported"], true);
    let again = once(Args::default());
    assert_eq!(again["complete"], false);
    assert_eq!(again["checks"]["artifact"], failed["checks"]["artifact"]);
    assert!(again.get("publish").is_none());
    assert_eq!(
        once(Args {
            redo: true,
            ..Args::default()
        })["step"],
        "artifact"
    );
}

#[test]
fn the_setup_check_goes_on_the_projects_own_site_named_after_it() {
    let folders = Folders::new("site");
    let pairs = harness_env(Kind::Codex, &folders.cache, "first");
    let once = |folders: &Folders| {
        setup_once(
            folders,
            &pairs,
            LINUX,
            &Args::default(),
            Err("not loaded".to_owned()),
            Ok(b"transfer".to_vec()),
        )
    };
    // No Site yet: a generic folder (`project`) asks the user to name it rather than forcing a
    // meaningless slug.
    let asking = once(&folders);
    let suggested = site::suggest(&Project::new(&folders.root));
    assert!(!suggested.specific);
    assert_eq!(asking["ask_user"], site::question(&suggested));
    assert!(
        asking["name_guidance"]
            .as_str()
            .is_some_and(|g| g.contains("do NOT use it as the Site name"))
    );
    let (script, _) = page_script(&folders);
    let next = asking["next"].as_str().expect("the steps");
    for said in [
        "create_site with `slug` and `title` set to the chosen slug",
        "Run `golf site --record <project_id> --name <the slug>` at once",
        "golf site init <checkout_path> --with-setup-check",
        "list_sites (role: \"owner\")",
        "You need the user only for the question in ask_user.",
        "If this session has no Sites tools, stop publishing (do not create or deploy a Site), run golf setup --check artifact=failed, then report that page publishing failed. Continue CAD work and repair the renderer stage before showing visual results",
        "If they say no, stop publishing (do not create or deploy a Site), run golf setup --check artifact=failed, then report that page publishing failed. Continue CAD work and repair the renderer stage before showing visual results",
        &format!("<the Site's URL>/setup-check/{script}"),
    ] {
        assert!(next.contains(said), "{said:?} is not in {next}");
    }
    let before = |steps: &str, first: &str, second: &str| {
        assert!(
            steps.find(first).expect(first) < steps.find(second).expect(second),
            "{steps}"
        );
    };
    before(
        next,
        "check the proposed slug with list_sites",
        "ask the user for approval",
    );
    before(
        next,
        "Set GOLF_WRITE_KEY_SHA256",
        "Call save_version_and_deploy_private",
    );
    assert!(!next.contains("golf-setup-check"), "{next}");
    assert!(!next.contains("search_sites"), "{next}");
    assert!(!next.contains("No pages yet."), "{next}");
    assert!(!next.contains("stop here"), "{next}");

    // The agent records the Site as the steps say; the check then deploys to it, in its folder.
    let project = Project::new(&folders.root);
    let made = ChatgptSite {
        project_id: "appgprj_1".to_owned(),
        name: "project-golf".to_owned(),
        url: None,
        other: serde_json::Map::new(),
    };
    site::record(&project, made.clone(), false).expect("golf site --record");
    let reusing = once(&folders);
    assert!(reusing.get("ask_user").is_none(), "{reusing:#}");
    let next = reusing["next"].as_str().expect("the steps");
    for said in [
        "this project's Site, project-golf (project_id appgprj_1)",
        "golf site setup-page <checkout_path> setup-check",
        "golf site init <checkout_path> --with-setup-check",
        "Leave every other page folder and `public/pages.json` intact.",
        "run golf site --forget, then golf setup again",
        "You do not need the user for this.",
    ] {
        assert!(next.contains(said), "{said:?} is not in {next}");
    }
    assert!(!next.contains("create_site"), "{next}");
    before(
        next,
        "Set GOLF_WRITE_KEY_SHA256",
        "Call save_version_and_deploy_private",
    );
    assert_eq!(reusing["publish"], asking["publish"]);
    let done = setup_once(
        &folders,
        &pairs,
        LINUX,
        &args(None, &[&format!("artifact={}", page_script(&folders).1)]),
        Err("not loaded".to_owned()),
        Ok(b"transfer".to_vec()),
    );
    assert_eq!(done["profile"], "codex-artifact", "{done:#}");
    assert_eq!(done["complete"], false);
    assert_eq!(done["step"], "site-feed");
    assert!(done.get("read_first").is_none());
    assert!(!done["next"].as_str().expect("site next").contains("Read "));
    assert!(
        done["probe_message"]
            .as_str()
            .is_some_and(|p| !p.is_empty())
    );
    for result in ["snapshot_only", "unavailable"] {
        let report = setup_once(
            &folders,
            &pairs,
            LINUX,
            &args(None, &[&format!("site-feed={result}")]),
            Err("not loaded".to_owned()),
            Ok(b"transfer".to_vec()),
        );
        assert_eq!(report["complete"], true, "{report:#}");
        assert_eq!(report["hosted"]["activity"], result);
        assert_eq!(report["hosted"]["page_replies"], "not_supported");
    }
    let live_status = project.out().join("live-status.json");
    let status = |generation: char| {
        json!({"format":1, "generation": generation.to_string().repeat(32), "routes":{"queue":true}, "page_access":"unknown","worker":true}).to_string()
    };
    fs::write(&live_status, status('a')).expect("first live server");
    let verified = setup_once(
        &folders,
        &pairs,
        LINUX,
        &args(None, &["site-feed=verified"]),
        Err("not loaded".to_owned()),
        Ok(b"transfer".to_vec()),
    );
    assert_eq!(verified["hosted"]["activity"], "verified", "{verified:#}");
    fs::write(live_status, status('b')).expect("restarted live server");
    assert_eq!(once(&folders)["step"], "site-feed");
    // The Site the check made is the one `golf site` gives for the project's pages.
    assert_eq!(site::recorded(&folders.root), Some(made));

    // A second project with a meaningful folder name proposes that slug and invites another name.
    let other = Folders {
        root: folders.root.with_file_name("Bracket Redesign"),
        cache: folders.cache.clone(),
        runtime: folders.runtime.clone(),
    };
    fs::create_dir_all(&other.root).expect("another project");
    let elsewhere = once(&other);
    let other_suggested = site::suggest(&Project::new(&other.root));
    assert!(other_suggested.specific);
    assert_eq!(other_suggested.slug, "bracket-redesign-golf");
    assert_eq!(elsewhere["ask_user"], site::question(&other_suggested));
    assert!(
        elsewhere["ask_user"]
            .as_str()
            .is_some_and(|q| q.contains("bracket-redesign-golf") && q.contains("different name"))
    );
    assert_eq!(site::recorded(&other.root), None);
    std::mem::forget(other);
}

#[test]
fn an_earlier_golfs_check_site_is_named_once_and_not_used() {
    let folders = Folders::new("old-site");
    fs::create_dir_all(&folders.cache).expect("the cache folder");
    let old = folders.cache.join("sites-check.json");
    fs::write(&old, "{\"project_id\": \"appgprj_old\"}\n").expect("an earlier golf's record");
    let pairs = harness_env(Kind::Codex, &folders.cache, "first");
    let once = || {
        setup_once(
            &folders,
            &pairs,
            LINUX,
            &Args::default(),
            Err("not loaded".to_owned()),
            Ok(b"transfer".to_vec()),
        )
    };
    let first = once();
    assert_eq!(
        first["tell_user"],
        "An earlier golf made a private ChatGPT Site named golf-setup-check (project_id \
         appgprj_old) for its checks. golf no longer uses it: its check page now goes on each \
         project's own Site. That Site still exists in your ChatGPT account. I cannot delete it; \
         you can, from your Sites."
    );
    let next = first["next"].as_str().expect("the steps");
    assert!(next.starts_with("First tell the user what tell_user says. "));
    assert!(!next.contains("appgprj_old"), "{next}");
    let suggested = site::suggest(&Project::new(&folders.root));
    assert_eq!(first["ask_user"], site::question(&suggested));
    assert!(!old.exists());
    assert!(once().get("tell_user").is_none());

    // A reply that could not carry the words leaves the record, so the next one says them.
    let folders = Folders::new("old-site-kept");
    fs::create_dir_all(&folders.cache).expect("the cache folder");
    let old = folders.cache.join("sites-check.json");
    fs::write(&old, "{}").expect("an earlier golf's record");
    let blocked = folders.root.join(".golf/live/setup-check");
    fs::create_dir_all(folders.root.join(".golf/live")).expect("local host directory");
    fs::write(&blocked, "a file where the check page's folder goes").expect("a file in the way");
    let pairs = harness_env(Kind::Codex, &folders.cache, "first");
    let once = || {
        setup_once(
            &folders,
            &pairs,
            LINUX,
            &Args::default(),
            Err("not loaded".to_owned()),
            Ok(b"transfer".to_vec()),
        )
    };
    let failed = once();
    assert!(
        failed["error"]
            .as_str()
            .is_some_and(|e| e.starts_with("writing the check page")),
        "{failed:#}"
    );
    assert!(old.exists());
    fs::remove_file(&blocked).expect("the file out of the way");
    assert!(once()["tell_user"].as_str().is_some_and(|told| {
        told.starts_with("An earlier golf made a private ChatGPT Site named golf-setup-check for")
    }));
    assert!(!old.exists());

    // With a live page there is no artifact step: the final reply says it.
    let folders = Folders::new("old-site-live");
    fs::create_dir_all(&folders.cache).expect("the cache folder");
    fs::write(folders.cache.join("sites-check.json"), "{}").expect("an earlier golf's record");
    let live = set_up(&folders, Kind::Codex, LINUX, Ok(None), None);
    assert_eq!(live["profile"], "codex-live", "{live:#}");
    assert!(live["tell_user"].as_str().is_some_and(|told| {
        told.starts_with("An earlier golf made a private ChatGPT Site named golf-setup-check for")
    }));
}

#[test]
fn a_page_waiting_from_an_older_golf_is_replaced_before_a_report() {
    let folders = Folders::new("older-page");
    let pairs = harness_env(Kind::Codex, &folders.cache, "first");
    let file = state_file(&folders.cache, &folders.root, Kind::Codex);
    let older = State {
        harness: Kind::Codex.name().to_owned(),
        session: Some("first".to_owned()),
        golf: "0.0.1".to_owned(),
        checks: BTreeMap::from([
            (
                "artifact".to_owned(),
                Check {
                    expected: Some("ab".repeat(32)),
                    ..Check::new(Outcome::Waiting, None)
                },
            ),
            (
                "live".to_owned(),
                Check::reported(Outcome::Failed, "no live route"),
            ),
        ]),
        ..State::default()
    };
    save(&file, &older).expect("an older golf's state");
    let reported = setup_once(
        &folders,
        &pairs,
        LINUX,
        &args(None, &["artifact=018f47"]),
        Ok(None),
        Ok(b"transfer".to_vec()),
    );
    assert!(
        reported["error"]
            .as_str()
            .is_some_and(|e| e.contains("no artifact check page waits")),
        "{reported:#}"
    );
    let step = setup_once(
        &folders,
        &pairs,
        LINUX,
        &Args::default(),
        Ok(None),
        Ok(b"transfer".to_vec()),
    );
    assert_eq!(step["step"], "artifact", "{step:#}");
    let (_, text) = page_script(&folders);
    let passed = setup_once(
        &folders,
        &pairs,
        LINUX,
        &args(None, &[&format!("artifact={text}")]),
        Ok(None),
        Ok(b"transfer".to_vec()),
    );
    assert_eq!(passed["profile"], "codex-artifact", "{passed:#}");
}

#[test]
fn the_script_is_shown_by_its_text_or_its_listing_line() {
    let given = "0123456789abcdef";
    let script = check_script(given);
    let size = check_script_text(given).len();
    assert!(shows_script(&check_script_text(given), given));
    assert!(shows_script(
        &format!("- \"{script}\"  text/javascript  {size} bytes"),
        given
    ));
    assert!(!shows_script(&format!("<script src=\"{script}\">"), given));
    assert!(!shows_script(
        &format!("{script}\n{size} bytes elsewhere"),
        given
    ));
    assert!(!shows_script(
        &format!("- \"{script}\"  text/javascript  1{size} bytes"),
        given
    ));
    assert!(!shows_script(
        &format!("the page (1{size} bytes) loads {script}"),
        given
    ));
    // Quotes and white space lost to a shell or a host that minifies.
    let text = check_script_text(given);
    assert!(shows_script(&text.replace('"', ""), given));
    assert!(shows_script(&text.replace(' ', ""), given));
    assert!(shows_script(&text.replace('"', "'"), given));
    assert!(is_page("<!DOCTYPE html><p>"));
    assert!(!is_page(&text));
    assert_eq!(token().len(), 16);
    assert_ne!(token(), token());
}

#[test]
fn a_wrong_report_fails_the_site_artifact_check() {
    let folders = Folders::new("wrong-code");
    let pairs = harness_env(Kind::Codex, &folders.cache, "first");
    let waiting = setup_once(
        &folders,
        &pairs,
        LINUX,
        &args(None, &["live=failed"]),
        Ok(None),
        Ok(b"transfer".to_vec()),
    );
    assert_eq!(waiting["step"], "artifact");
    for left in [2, 1] {
        let wrong = setup_once(
            &folders,
            &pairs,
            LINUX,
            &args(None, &["artifact=data.js,index.html"]),
            Ok(None),
            Ok(b"transfer".to_vec()),
        );
        assert!(
            wrong["error"]
                .as_str()
                .is_some_and(|e| e.contains(&format!("{left} tries left"))),
            "{wrong:#}"
        );
    }
    let reported = setup_once(
        &folders,
        &pairs,
        LINUX,
        &args(None, &["artifact=000000"]),
        Ok(None),
        Ok(b"transfer".to_vec()),
    );
    assert_eq!(reported["complete"], false);
    assert!(reported["profile"].is_null());
    assert_eq!(reported["checks"]["artifact"]["result"], "failed");
    let refused = setup_once(
        &folders,
        &pairs,
        LINUX,
        &args(None, &["artifact=123456"]),
        Ok(None),
        Ok(b"transfer".to_vec()),
    );
    assert!(refused.get("error").is_some());
}

#[test]
fn diagnostics_leave_existing_skills_in_place() {
    let folders = Folders::new("upgrade");
    old_set(
        &folders.root,
        ".agents/skills",
        Profile::CodexLive,
        "codex-live-golf-cad",
    );
    let skill = folders
        .root
        .join(".agents/skills/codex-live-golf-cad/SKILL.md");
    let old = fs::read_to_string(&skill).expect("old skill");
    fs::write(&skill, format!("{old}My note.\n")).expect("edit");
    let unrelated = folders.root.join(".agents/skills/my-skill/SKILL.md");
    fs::create_dir_all(unrelated.parent().expect("parent")).expect("folder");
    fs::write(&unrelated, "Mine\n").expect("unrelated skill");
    let done = set_up(&folders, Kind::Codex, LINUX, Ok(None), None);
    assert_eq!(done["complete"], true);
    assert_eq!(
        fs::read_to_string(&skill).expect("existing skill"),
        format!("{old}My note.\n")
    );
    assert!(
        folders
            .root
            .join(".agents/skills/.golf-installed.json")
            .is_file()
    );
    assert_eq!(
        fs::read_to_string(unrelated).expect("unrelated skill"),
        "Mine\n"
    );
    assert!(folders.root.join(".golf/pages/prepare.py").is_file());
}

#[test]
fn the_channel_is_kept_and_checked() {
    let folders = Folders::new("channel");
    let pairs = harness_env(Kind::ClaudeCode, &folders.cache, "first");
    let reply = setup_once(
        &folders,
        &pairs,
        LINUX,
        &Args {
            channel: Some("candidate".to_owned()),
            ..args(None, &[])
        },
        Ok(None),
        Ok(Vec::new()),
    );
    assert_eq!(reply["complete"], true);
    let again = setup_once(
        &folders,
        &pairs,
        LINUX,
        &Args {
            redo: true,
            ..args(None, &[])
        },
        Ok(None),
        Ok(Vec::new()),
    );
    assert_eq!(again["complete"], true);
    let record = read_record(&folders.root)
        .expect("the project file")
        .expect("the record");
    assert_eq!(record.channel, "beta");
    let branch = setup_once(
        &folders,
        &pairs,
        LINUX,
        &Args {
            channel: Some("branch-feature-123".to_owned()),
            ..args(None, &[])
        },
        Ok(None),
        Ok(Vec::new()),
    );
    assert_eq!(branch["complete"], true);
    assert_eq!(
        read_record(&folders.root).unwrap().unwrap().channel,
        "branch-feature-123"
    );
    let refused = setup_once(
        &folders,
        &pairs,
        LINUX,
        &Args {
            channel: Some("branch-bad/name".to_owned()),
            ..args(None, &[])
        },
        Ok(None),
        Ok(Vec::new()),
    );
    assert!(refused.get("error").is_some());
    assert_eq!(
        channel(
            None,
            Some(&SetupRecord {
                channel: "candidate".to_owned(),
                ..SetupRecord::default()
            })
        )
        .unwrap(),
        "beta"
    );
    assert!(channel(Some("branch-"), None).is_err());
}

#[test]
fn the_diagnose_page_computes_golfs_code_and_hash() {
    assert_eq!(check_code(0, CHECK_VOLUME), "190056");
    assert_eq!(check_code(999_999, 1), "007918");
    assert!(DIAGNOSE_SCRIPT.contains("((data?.seed ?? 0) + Math.round(volume) * 7919) % 1000000"));
    assert!(DIAGNOSE_PAGE.contains("<script type=\"module\" src=\"diagnose.js\">"));
    assert!(CHECK_SCRIPT.contains("cuboid(2, 3, 4)"));
    assert_eq!(2 * 3 * 4, CHECK_VOLUME);
    assert_eq!(fnv1a(b""), 0x811c_9dc5);
    assert_eq!(fnv1a(b"a"), 0xe40c_292c);
    assert!(DIAGNOSE_SCRIPT.contains("0x811c9dc5") && DIAGNOSE_SCRIPT.contains("0x01000193"));
}

#[test]
fn diagnose_writes_its_page_and_leaves_setups_results() {
    let folders = Folders::new("diagnose");
    let pairs = harness_env(Kind::ClaudeCode, &folders.cache, "first");
    let diagnose = Args {
        command: Some(SetupCommand::Diagnose),
        ..Args::default()
    };
    let reply = setup_once(
        &folders,
        &pairs,
        LINUX,
        &diagnose,
        Err("the live check must not run".to_owned()),
        Ok(b"transfer".to_vec()),
    );
    assert_eq!(reply["step"], "diagnose", "{reply:#}");
    let folder = folders.root.join(".golf/live/setup-diagnose");
    assert_eq!(
        fs::read(folder.join("model.golf-transfer")).ok(),
        Some(b"transfer".to_vec())
    );
    let data = fs::read_to_string(folder.join("data.js")).expect("the page's data");
    assert!(
        data.contains(&format!("\"fnv\":\"{:08x}\"", fnv1a(b"transfer"))),
        "{data}"
    );
    let seed = data
        .split("\"seed\":")
        .nth(1)
        .and_then(|rest| rest.split([',', '}']).next())
        .and_then(|seed| seed.parse().ok())
        .expect("a seed");
    assert_eq!(reply["expected_code"], check_code(seed, CHECK_VOLUME));
    assert!(data.contains(&format!("\"code\":\"{}\"", check_code(seed, CHECK_VOLUME))));
    assert_eq!(
        fs::read_to_string(folder.join("diagnose.js"))
            .ok()
            .as_deref(),
        Some(DIAGNOSE_SCRIPT)
    );
    let files = &reply["publish"]["files"];
    assert_eq!(
        files["model.golf-transfer"]["contentType"],
        "application/wasm"
    );
    assert!(files.get("cinema.js").is_some() && files.get("data.js").is_some());
    assert_eq!(reply["publish"]["capabilities"], json!({"db": {}}));
    assert!(reply["next"].as_str().is_some_and(|n| {
        n.contains("mcp__claude-artifacts__list_files")
            && n.contains("mcp__claude-artifacts__db_get")
    }));
    assert!(!state_file(&folders.cache, &folders.root, Kind::ClaudeCode).exists());
    // Over a set-up project, diagnose changes neither the results nor the project file.
    set_up(&folders, Kind::ClaudeCode, LINUX, Ok(None), None);
    let results = state_file(&folders.cache, &folders.root, Kind::ClaudeCode);
    let project = local_setup(&folders.root).join("record.json");
    let before = (fs::read(&results).ok(), fs::read(&project).ok());
    let again = setup_once(
        &folders,
        &pairs,
        LINUX,
        &diagnose,
        Err("the live check must not run".to_owned()),
        Ok(b"transfer".to_vec()),
    );
    assert_eq!(again["step"], "diagnose");
    assert_eq!((fs::read(&results).ok(), fs::read(&project).ok()), before);
    fs::remove_file(folders.runtime.join("worker.js")).expect("a runtime file goes missing");
    let missing = setup_once(
        &folders,
        &pairs,
        LINUX,
        &diagnose,
        Ok(None),
        Ok(b"transfer".to_vec()),
    );
    assert!(
        missing["error"]
            .as_str()
            .is_some_and(|e| e.contains("worker.js")),
        "{missing:#}"
    );
    assert!(missing.get("complete").is_none());
    let no_runtime = setup_with(
        &folders,
        &pairs,
        LINUX,
        &diagnose,
        Ok(None),
        Ok(b"transfer".to_vec()),
        false,
    );
    assert!(no_runtime.get("error").is_some());
}

#[test]
fn a_failure_reported_first_in_a_new_session_is_kept_until_redo() {
    let folders = Folders::new("reported");
    set_up(&folders, Kind::ClaudeCode, LINUX, Ok(None), None);
    let second = harness_env(Kind::ClaudeCode, &folders.cache, "second");
    let moved = setup_once(
        &folders,
        &second,
        LINUX,
        &args(None, &["live=failed"]),
        Ok(None),
        Ok(b"transfer".to_vec()),
    );
    assert_eq!(moved["step"], "artifact", "{moved:#}");
    assert_eq!(moved["checks"]["live"]["result"], "failed");
    let failed = setup_once(
        &folders,
        &second,
        LINUX,
        &args(None, &["artifact=failed"]),
        Ok(None),
        Ok(b"transfer".to_vec()),
    );
    assert_eq!(failed["complete"], false);
    assert!(failed["profile"].is_null());
    let third = harness_env(Kind::ClaudeCode, &folders.cache, "third");
    let later = setup_once(
        &folders,
        &third,
        LINUX,
        &Args::default(),
        Ok(None),
        Ok(b"transfer".to_vec()),
    );
    assert_eq!(later["complete"], false, "{later:#}");
    assert!(later["profile"].is_null());
    let redone = setup_once(
        &folders,
        &third,
        LINUX,
        &Args {
            redo: true,
            ..Args::default()
        },
        Ok(None),
        Ok(b"transfer".to_vec()),
    );
    assert_eq!(redone["profile"], "claude-live");
}

#[test]
fn a_project_where_setup_never_ran_gets_no_setup_notice() {
    let folders = Folders::new("never");
    for kind in [Kind::ClaudeCode, Kind::ClaudeRemote, Kind::Codex] {
        let pairs = harness_env(kind, &folders.cache, "first");
        assert_eq!(mismatch(&folders.root, &environment(&pairs)), None);
    }
}

#[test]
fn a_changed_environment_in_one_session_runs_the_probes_again() {
    let folders = Folders::new("entrypoint");
    set_up(&folders, Kind::ClaudeCode, LINUX, Ok(None), None);
    let mut sdk = harness_env(Kind::ClaudeCode, &folders.cache, "first");
    sdk.retain(|(name, _)| *name != "CLAUDE_CODE_ENTRYPOINT");
    sdk.push(("CLAUDE_CODE_ENTRYPOINT", "sdk-cli".to_owned()));
    assert!(mismatch(&folders.root, &environment(&sdk)).is_some());
    let reply = setup_once(
        &folders,
        &sdk,
        LINUX,
        &Args::default(),
        Err("print or SDK mode".to_owned()),
        Ok(b"transfer".to_vec()),
    );
    assert_eq!(reply["step"], "artifact", "{reply:#}");
}

/// How setup comes to each profile in a shared folder: the harness and what its checks find.
fn reaching(profile: Profile) -> (Kind, Live, Option<bool>) {
    match profile {
        Profile::ClaudeLive => (Kind::ClaudeCode, Ok(None), None),
        Profile::ClaudeArtifact => (Kind::ClaudeRemote, Ok(None), Some(true)),
        Profile::CodexLive => (Kind::Codex, Ok(None), None),
        Profile::CodexArtifact => (Kind::Codex, Err("not loaded".to_owned()), Some(true)),
    }
}

#[test]
fn another_profiles_set_stops_setup_until_the_agent_adds_or_replaces() {
    let claude = [Profile::ClaudeLive, Profile::ClaudeArtifact];
    let agents = [Profile::CodexLive, Profile::CodexArtifact];
    for (skills, profiles) in [(".claude/skills", claude), (".agents/skills", agents)] {
        for first in profiles {
            for second in profiles.into_iter().filter(|p| *p != first) {
                let at = format!("{skills}: {first} then {second}");
                let folders = Folders::new("pair");
                // Each person's setup results are on their own computer.
                let mine = folders.cache.join("first");
                let theirs = folders.cache.join("second");
                let reach = |profile: Profile| {
                    let (kind, live, artifact) = reaching(profile);
                    (kind, live, artifact)
                };
                let (kind, live, artifact) = reach(first);
                let done = set_up_as(&folders, &mine, kind, LINUX, live, artifact);
                assert_eq!(done["profile"], first.name(), "{at}: {done:#}");
                let folder = folders.root.join(skills);
                let before = files(&folder);
                let (kind, live, artifact) = reach(second);
                let stopped = set_up_as(&folders, &theirs, kind, LINUX, live.clone(), artifact);
                assert_eq!(stopped["complete"], true, "{at}: {stopped:#}");
                assert_eq!(stopped["profile"], second.name(), "{at}");
                assert_eq!(files(&folder), before, "{at}: setup did not install skills");
                assert!(folders.root.join(".golf/pages/prepare.py").is_file());
            }
        }
    }
}

#[test]
fn the_artifact_check_needs_no_page_runtime() {
    let folders = Folders::new("no-runtime");
    set_up(&folders, Kind::ClaudeCode, LINUX, Ok(None), None);
    let pairs = harness_env(Kind::ClaudeCode, &folders.cache, "first");
    let reply = setup_with(
        &folders,
        &pairs,
        LINUX,
        &args(None, &["live=failed"]),
        Ok(None),
        Ok(b"transfer".to_vec()),
        false,
    );
    assert_eq!(reply["step"], "artifact", "{reply:#}");
    let reply = setup_with(
        &folders,
        &pairs,
        LINUX,
        &args(None, &["artifact=failed"]),
        Ok(None),
        Ok(b"transfer".to_vec()),
        false,
    );
    assert_eq!(reply["complete"], false, "{reply:#}");
    assert!(reply["profile"].is_null());
    assert!(
        !folders
            .root
            .join(".claude/skills/claude-live-golf-cad/live.md")
            .exists()
    );
    assert!(
        reply["tell_user"]
            .as_str()
            .is_some_and(|t| t.contains("--redo"))
    );
}

#[test]
fn a_sandbox_live_probe_still_allows_commands_without_escalation_advice() {
    let folders = Folders::new("sandbox");
    let pairs = harness_env(Kind::ClaudeCode, &folders.cache, "first");
    let reply = setup_once(
        &folders,
        &pairs,
        LINUX,
        &Args::default(),
        Err("sandbox:a sandbox".to_owned()),
        Ok(b"transfer".to_vec()),
    );
    assert_eq!(
        (reply["complete"].clone(), reply["step"].clone()),
        (json!(false), json!("live"))
    );
    assert!(
        reply["next"]
            .as_str()
            .is_some_and(|n| n.contains("command routes") && !n.contains("sandbox bypass"))
    );
    let outside = setup_once(
        &folders,
        &pairs,
        LINUX,
        &Args::default(),
        Ok(None),
        Ok(b"transfer".to_vec()),
    );
    assert_eq!(outside["profile"], "claude-live");
    // A cache folder that cannot be written, as in a sandbox, is not a failed run check.
    let folders = Folders::new("sandbox-cache");
    let pairs = harness_env(Kind::ClaudeCode, &folders.cache, "first");
    fs::create_dir_all(folders.cache.parent().expect("a parent")).expect("a folder");
    fs::write(&folders.cache, "not a folder").expect("a file in the way");
    let reply = setup_once(
        &folders,
        &pairs,
        LINUX,
        &args(None, &[]),
        Ok(None),
        Ok(b"transfer".to_vec()),
    );
    assert!(
        reply.get("stop").is_none() && reply.get("tell_user").is_none(),
        "{reply:#}"
    );
    assert_eq!(reply["profile"], "claude-live", "{reply:#}");
    assert!(folders.root.join(".golf/setup/run-check/check.py").exists());
    assert!(folders.root.join(".golf/setup/claude-code.json").exists());
}

#[test]
fn run_check_uses_project_when_only_cache_scratch_is_blocked() {
    let folders = Folders::new("scratch-blocked");
    let cached = project_folder(&folders.cache, &folders.root);
    fs::create_dir_all(&cached).expect("make the cache folder");
    fs::write(cached.join("run-check"), "blocked").expect("block the run-check folder");
    let pairs = harness_env(Kind::ClaudeCode, &folders.cache, "first");
    let reply = setup_once(
        &folders,
        &pairs,
        LINUX,
        &Args::default(),
        Ok(None),
        Ok(vec![]),
    );
    assert_eq!(reply["complete"], true, "{reply:#}");
    assert!(folders.root.join(".golf/setup/run-check/check.py").exists());
}

#[test]
fn cache_fallback_keeps_results_when_the_cache_becomes_writable() {
    let folders = Folders::new("cache-recovered");
    fs::write(&folders.cache, "blocked").expect("block the cache folder");
    let pairs = harness_env(Kind::ClaudeCode, &folders.cache, "first");
    let first = setup_once(
        &folders,
        &pairs,
        LINUX,
        &args(None, &[]),
        Ok(None),
        Ok(vec![]),
    );
    assert_eq!(first["complete"], true, "{first:#}");
    assert!(folders.root.join(".golf/setup/claude-code.json").exists());
    fs::remove_file(&folders.cache).expect("remove the block");
    let again = setup_once(
        &folders,
        &pairs,
        LINUX,
        &args(None, &[]),
        Ok(None),
        Err("the probe should not run again".to_owned()),
    );
    assert_eq!(again["complete"], true, "{again:#}");
}

#[test]
fn setup_names_both_folders_when_neither_can_be_written() {
    let folders = Folders::new("both-blocked");
    fs::write(&folders.cache, "blocked").expect("block the cache folder");
    fs::write(folders.root.join(".golf"), "blocked").expect("block local diagnostic state");
    let pairs = harness_env(Kind::ClaudeCode, &folders.cache, "first");
    let reply = setup_once(
        &folders,
        &pairs,
        LINUX,
        &args(None, &[]),
        Ok(None),
        Ok(vec![]),
    );
    let error = reply["error"].as_str().expect("storage error");
    assert!(
        error.contains(
            &project_folder(&folders.cache, &folders.root)
                .display()
                .to_string()
        )
    );
    assert!(error.contains(&local_setup(&folders.root).display().to_string()));
    assert!(error.contains("Not a directory"));
    assert!(error.contains("outside the sandbox"));
}

#[test]
fn masked_skills_path_names_the_path_and_the_required_command() {
    let folders = Folders::new("masked-skills");
    fs::create_dir_all(folders.root.join(".claude")).expect("make the Claude folder");
    fs::write(folders.root.join(".claude/skills"), "masked").expect("mask the skills folder");
    let pairs = harness_env(Kind::ClaudeCode, &folders.cache, "first");
    let reply = setup_once(
        &folders,
        &pairs,
        LINUX,
        &args(None, &[]),
        Ok(None),
        Ok(b"transfer".to_vec()),
    );
    assert_eq!(reply["complete"], true, "{reply:#}");
    assert_eq!(
        fs::read_to_string(folders.root.join(".claude/skills"))
            .ok()
            .as_deref(),
        Some("masked")
    );
    assert!(folders.root.join(".golf/pages/prepare.py").is_file());
}

#[test]
fn setup_keeps_what_a_newer_golf_recorded_for_the_harness() {
    let folders = Folders::new("future");
    set_up(&folders, Kind::ClaudeCode, LINUX, Ok(None), None);
    update_record(&folders.root, |record| {
        if let Some(installed) = record.harnesses.get_mut("claude-code") {
            installed.other.insert("future".into(), json!(true));
        }
    })
    .expect("a newer golf's field");
    let pairs = harness_env(Kind::ClaudeCode, &folders.cache, "first");
    setup_once(
        &folders,
        &pairs,
        LINUX,
        &Args {
            redo: true,
            ..args(None, &[])
        },
        Ok(None),
        Ok(Vec::new()),
    );
    let record = read_record(&folders.root)
        .expect("the project file")
        .expect("the record");
    assert_eq!(
        record.harnesses["claude-code"].other.get("future"),
        Some(&json!(true))
    );
}

#[test]
fn versions_compare_in_release_order() {
    let key = |v| version_key(v).expect("a version");
    assert!(key("0.1.0rc3") > key("0.1.0-rc.2"));
    assert!(key("0.1.0") > key("0.1.0-rc.23"));
    assert!(key("0.2.0a1") > key("0.1.9"));
    assert_eq!(key("0.1.0-rc.3"), key("0.1.0rc3"));
    assert!(version_key("latest").is_none());
    // A beta build is older than its final release and newer than the one before.
    assert!(key("0.1.0.dev20261126000000") < key("0.1.0a1"));
    assert!(key("0.1.0.dev20261126000000") < key("0.1.0"));
    assert!(key("0.1.0.dev20261126000000") > key("0.0.9"));
    assert!(key("0.1.0.dev20261127000000") > key("0.1.0.dev20261126000000"));
    assert!(key("0.3.2.dev20261209000000") > key("0.3.1"));
}

#[test]
fn newest_uses_the_channel_index_and_compares_build_ids() {
    let folders = Folders::new("newest-channel");
    let pairs = harness_env(Kind::ClaudeCode, &folders.cache, "first");
    let env = environment(&pairs);
    let old = "0123456789abcdef0123456789abcdef";
    let new = "fedcba9876543210fedcba9876543210";
    {
        let channel = "branch-feature-123";
        let url = format!(
            "https://github.com/designonce/golf-live/releases/download/{channel}/{channel}.json"
        );
        assert_eq!(
            newest_with(channel, &env, |requested| {
                assert_eq!(requested, url);
                let mut builds = serde_json::Map::new();
                builds.insert(std::env::consts::OS.to_owned(), json!(new));
                builds.insert("other-os".to_owned(), json!(old));
                let release = channel;
                Some(json!({"tag": channel, "release": release,
                    "version": "0.2.0.dev20261126000000", "builds": builds,
                    "install": format!("uv tool install --force --index-url https://designonce.github.io/golf-live/{channel}/simple/ 'design-once==0.2.0.dev20261126000000'"),
                    "install_fallback": format!("uv tool install --force 'https://github.com/designonce/golf-live/releases/download/{release}/design_once-0.2.0.dev20261126000000-py3-none-any.whl'")}))
            })
            .as_deref(),
            Some(new)
        );
        assert_eq!(
            newest_with(channel, &env, |_| panic!("cached")),
            Some(new.to_owned())
        );
        let message =
            newer_message(channel, new, Some(old)).expect("new build must announce an update");
        assert!(message.contains("newer build"));
        assert!(message.contains("/design-once-feature-123:design-once update"));
        assert!(message.contains("update design-once-feature-123@golf-live"));
        assert!(message.contains("refresh the golf-live marketplace"));
        assert!(message.contains("codex plugin marketplace upgrade golf-live"));
        assert!(message.contains("claude plugin update design-once-feature-123@golf-live"));
        assert_eq!(newer_message(channel, new, Some(new)), None);
        assert_eq!(newer_message(channel, new, None), None);
    }
    let beta = format!("0.3.2.dev20261209000000|{new}");
    assert_eq!(
        newest_with("beta", &env, |url| {
            assert_eq!(
                url,
                "https://raw.githubusercontent.com/designonce/DesignOnce/plugin/beta/plugins/design-once/skills/design-once/golf.json"
            );
            Some(
                json!({"version": "0.3.2.dev20261209000000", "channel": "beta",
                "protocol": golf_live_protocol::PROTOCOL_VERSION.trim(),
                "build_id": {"linux": new, "windows": new, "other-os": old}}),
            )
        }),
        Some(beta.clone())
    );
    assert_eq!(
        newest_with("candidate", &env, |_| panic!("cached beta")),
        Some(beta.clone())
    );
    assert!(newer_message("beta", &beta, Some(new)).is_some());
    assert_eq!(
        newer_message("beta", &format!("0.0.1.dev1|{new}"), Some(old)),
        None
    );
    let candidate =
        newer_message("candidate", &beta, Some(old)).expect("candidate has a newer beta build");
    assert!(candidate.contains("/design-once-beta:design-once update"));
    assert!(candidate.contains("update design-once-beta@design-once"));
    assert!(candidate.contains("Beta installs from PyPI."));
    let full = newer_message("full", "999.0.0", Some(old)).expect("full has a newer version");
    assert!(full.contains("/design-once:design-once update"));
    assert!(!full.contains("golf-live marketplace"));
    assert_eq!(newer_message("full", "0.0.0", Some(old)), None);
}

#[test]
fn no_update_check_makes_no_request_and_reads_no_cached_version() {
    let folders = Folders::new("newest-off");
    let pairs = harness_env(Kind::ClaudeCode, &folders.cache, "first");
    let with = |value: &str| {
        let mut pairs = pairs.clone();
        pairs.push(("GOLF_NO_UPDATE_CHECK", value.to_owned()));
        pairs
    };
    let index = || Some(json!({"info": {"version": "999.0.0"}}));
    assert_eq!(
        newest_with("full", &environment(&pairs), |_| index()).as_deref(),
        Some("999.0.0")
    );
    let off = with("1");
    let off = environment(&off);
    assert_eq!(newest_with("full", &off, |_| panic!("no request")), None);
    assert_eq!(newest_with("beta", &off, |_| panic!("no request")), None);
    let zero = with("0");
    assert_eq!(
        newest_with("full", &environment(&zero), |_| panic!("cached")).as_deref(),
        Some("999.0.0")
    );
}

#[test]
fn failed_and_invalid_indexes_are_cached_without_claiming_a_new_build() {
    let folders = Folders::new("newest-invalid");
    let pairs = harness_env(Kind::ClaudeCode, &folders.cache, "first");
    let env = environment(&pairs);
    assert_eq!(
        newest_with("branch-a", &env, |_| Some(
            json!({"tag": "branch-b", "build": "wrong"})
        )),
        None
    );
    assert_eq!(
        newest_with("branch-a", &env, |_| panic!("cached failure")),
        None
    );
    assert_eq!(
        newest_with("beta", &env, |_| Some(
            json!({"channel": "branch-a", "version": "0.3.2.dev1",
            "protocol": golf_live_protocol::PROTOCOL_VERSION.trim(),
            "build_id": {"linux": "0123456789abcdef0123456789abcdef",
                "windows": "0123456789abcdef0123456789abcdef"}})
        )),
        None
    );
    assert_eq!(
        newest_with("beta", &env, |_| panic!("cached invalid beta")),
        None
    );
    let folders = Folders::new("newest-invalid-protocol");
    let pairs = harness_env(Kind::ClaudeCode, &folders.cache, "first");
    assert_eq!(
        newest_with("beta", &environment(&pairs), |_| Some(json!({
            "channel": "beta", "version": "0.3.2.dev1", "protocol": "wrong",
            "build_id": {"linux": "0123456789abcdef0123456789abcdef",
                "windows": "0123456789abcdef0123456789abcdef"}}))),
        None
    );
    assert_eq!(
        newest_with("full", &env, |url| {
            assert_eq!(url, "https://pypi.org/pypi/design-once/json");
            Some(json!({"info": {"version": "0.1.0"}}))
        }),
        Some("0.1.0".to_owned())
    );
}

#[test]
fn plain_setup_does_not_run_the_scratch_check_or_print_a_table() {
    let folders = Folders::new("plain-no-scratch");
    let pairs = harness_env(Kind::Other, &folders.cache, "first");
    let env = environment(&pairs);
    let mut runs = |_: &Path| -> Result<Vec<u8>, RunCheckError> {
        panic!("plain setup must not run the scratch check")
    };
    let mut setup = Setup {
        root: &folders.root,
        exe: Path::new("/golf"),
        env: &env,
        cache: folders.cache.clone(),
        platform: LINUX,
        run_probe: &mut runs,
        runtime: None,
        live_probe: None,
    };
    let reply = run(
        &mut setup,
        &Args {
            harness: Some("claude-remote".to_owned()),
            page: Some("https://claude.ai/artifact/plain".to_owned()),
            ..Args::default()
        },
    );
    assert_eq!(reply["profile"], "claude-artifact", "{reply:#}");
    assert!(reply.get("complete").is_none(), "{reply:#}");
    assert!(reply["summary"].is_null(), "{reply:#}");
    assert!(!folders.root.join(".golf/setup/run-check").exists());
    assert!(
        !project_folder(&folders.cache, &folders.root)
            .join("run-check")
            .exists()
    );
    assert!(reply.get("next").is_none());
}

#[test]
fn headless_check_does_not_probe_live_or_make_a_page() {
    let folders = Folders::new("headless-check");
    let cli = crate::Cli::try_parse_from(["golf", "setup", "--check", "--no-page"])
        .expect("unmarked headless setup command parses");
    let crate::Command::Setup(args) = cli.command else {
        panic!("headless command is setup");
    };
    let reply = setup_once(
        &folders,
        &Pairs::new(),
        LINUX,
        &args,
        Err("the live check must not run".to_owned()),
        Ok(b"transfer".to_vec()),
    );
    assert_eq!(
        reply,
        json!({"complete": true, "summary": "Run check passed.", "diagnostic": {"run": "passed"}, "page": false,
            "next": FULL_CHECK})
    );
    assert!(!folders.root.join(".golf/live/setup-check").exists());
    assert!(!folders.root.join(".golf/pages").exists());
    let failed = setup_once(
        &folders,
        &Pairs::new(),
        LINUX,
        &Args {
            no_page: true,
            checks: vec!["diagnostic".to_owned()],
            ..Args::default()
        },
        Err("the live check must not run".to_owned()),
        Err("worker unavailable".to_owned()),
    );
    assert_eq!(
        failed,
        json!({"complete": false, "summary": "Run check failed.",
        "error": "worker unavailable", "diagnostic": {"run": "failed"}, "page": false})
    );
}

#[test]
fn codex_checks_the_catalog_of_the_existing_static_site() {
    let folders = Folders::new("codex-static-catalog");
    fs::create_dir_all(folders.root.join(".openai")).expect("hosting folder");
    fs::create_dir_all(folders.root.join("dist/golf")).expect("static folder");
    fs::write(
        folders.root.join(".openai/hosting.json"),
        r#"{"project_id":"appgprj_test","static":{"directory":"dist"}}"#,
    )
    .expect("hosting config");
    let catalog = br#"{"models":{}}"#;
    let path = folders.root.join("dist/golf/project.json");
    fs::write(&path, catalog).expect("catalog");
    let pairs = harness_env(Kind::Codex, &folders.cache, "first");
    let check = |reports: &[&str]| {
        setup_once(
            &folders,
            &pairs,
            LINUX,
            &args(None, reports),
            Err("sandbox:No local IPC".to_owned()),
            Ok(b"transfer".to_vec()),
        )
    };
    let pending = check(&[]);
    assert_eq!(pending["snapshot"]["project_id"], "appgprj_test");
    assert!(pending.get("ask_user").is_none());
    assert!(pending.get("publish").is_none());
    assert!(check(&["artifact=wrong"]).get("error").is_some());
    let report = format!("artifact={:x}", Sha256::digest(catalog));
    let done = check(&[&report]);
    assert_eq!(done["complete"], true, "{done}");
    assert_eq!(done["hosted"]["activity"], "snapshot_only");
    fs::write(path, br#"{"models":{},"revision":2}"#).expect("changed catalog");
    assert_eq!(check(&[])["snapshot"]["host_readback"], "pending");
}

/// Runs setup with a diagnostic that may not write outside the project, or nowhere where
/// `nowhere`, as the diagnostic reports a denied write (`PermissionError`, Windows' WinError 5).
fn setup_where_writes_are_denied(folders: &Folders, nowhere: bool) -> Value {
    let pairs = harness_env(Kind::ClaudeCode, &folders.cache, "first");
    let env = environment(&pairs);
    let root = folders.root.clone();
    let mut runs = |folder: &Path| match nowhere || !folder.starts_with(&root) {
        true => Err(RunCheckError::Storage {
            path: folder.join("build"),
            source: io::Error::new(
                io::ErrorKind::PermissionDenied,
                "[WinError 5] Access is denied",
            ),
        }),
        false => Ok(b"transfer".to_vec()),
    };
    let probe = |_: Kind| Ok(LiveFound::default());
    let mut setup = Setup {
        root: &folders.root,
        exe: Path::new("/golf"),
        env: &env,
        cache: folders.cache.clone(),
        platform: LINUX,
        run_probe: &mut runs,
        runtime: Some(folders.runtime.clone()),
        live_probe: Some(&probe),
    };
    run(&mut setup, &args(None, &["diagnostic"]))
}

#[test]
fn a_diagnostic_denied_its_cache_folder_runs_in_the_project() {
    let folders = Folders::new("diagnostic-denied");
    let reply = setup_where_writes_are_denied(&folders, false);
    assert!(
        reply.get("stop").is_none() && reply.get("tell_user").is_none(),
        "{reply:#}"
    );
    assert_eq!(reply["checks"]["run"]["result"], "passed", "{reply:#}");
    assert!(folders.root.join(".golf/setup/run-check/check.py").exists());
}

#[test]
fn a_diagnostic_denied_every_folder_is_not_a_failed_golf() {
    let folders = Folders::new("diagnostic-denied-everywhere");
    let reply = setup_where_writes_are_denied(&folders, true);
    assert!(
        reply.get("stop").is_none() && reply.get("tell_user").is_none(),
        "{reply:#}"
    );
    assert_eq!(reply["step"], "run", "{reply:#}");
    let next = reply["next"].as_str().expect("what to do next");
    assert!(
        next.contains("outside the sandbox") && next.contains("WinError 5"),
        "{next}"
    );
}

#[test]
fn the_diagnostic_exits_with_the_status_setup_takes_for_storage() {
    assert!(CHECK_SCRIPT.contains(&format!("\nSTORAGE_EXIT = {STORAGE_EXIT}\n")));
}
