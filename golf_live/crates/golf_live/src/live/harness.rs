/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Which agent harness runs golf, from golf's environment, and whether the page can wake it.

use std::io;
use std::path::Path;
use std::path::PathBuf;

use serde_json::Value;
use serde_json::json;

use super::claude;
use super::codex;
use super::wake::Agent;
use super::wake::Route;
use super::wake::Session;

/// Reads an environment variable.
pub(crate) type Env<'a> = &'a dyn Fn(&str) -> Option<String>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Harness {
    /// Claude Code on this computer: the CLI, an IDE or the desktop app's Code tab.
    ClaudeCode,
    /// Claude Code in the cloud: Cowork or Claude Code on the web.
    ClaudeRemote,
    /// Codex on this computer.
    Codex,
    Unknown,
}

impl Harness {
    pub(crate) fn detect(env: Env) -> Self {
        let set = |name: &str| env(name).is_some_and(|v| !v.is_empty());
        let remote = env("CLAUDE_CODE_REMOTE");
        if remote
            .as_deref()
            .is_some_and(|value| !value.is_empty() && value != "true")
        {
            return Harness::Unknown;
        }
        if Self::claude_marker(env) && set("CODEX_THREAD_ID") {
            return Harness::Unknown;
        }
        if Self::remote_marker(env) {
            Harness::ClaudeRemote
        } else if set("CLAUDE_CODE_SESSION_ID") {
            Harness::ClaudeCode
        } else if set("CODEX_THREAD_ID") {
            Harness::Codex
        } else {
            Harness::Unknown
        }
    }

    pub(crate) fn remote_marker(env: Env) -> bool {
        env("CLAUDE_CODE_REMOTE").as_deref() == Some("true")
            || env("CLAUDE_CODE_ENTRYPOINT").as_deref() == Some("remote_cowork")
            || env("CLAUDE_CODE_SESSION_ORIGIN").as_deref() == Some("claude_ai_chat")
    }

    pub(crate) fn claude_marker(env: Env) -> bool {
        Self::remote_marker(env)
            || env("CLAUDE_CODE_SESSION_ID").is_some_and(|value| !value.is_empty())
    }

    pub(crate) fn name(self) -> &'static str {
        match self {
            Harness::ClaudeCode => "claude-code",
            Harness::ClaudeRemote => "claude-remote",
            Harness::Codex => "codex",
            Harness::Unknown => "unknown",
        }
    }

    pub(crate) fn session(self, env: Env) -> Option<Session> {
        let id = match self {
            Harness::ClaudeCode | Harness::ClaudeRemote => env("CLAUDE_CODE_SESSION_ID"),
            Harness::Codex => env("CODEX_THREAD_ID"),
            Harness::Unknown => None,
        }?;
        Some(Session {
            harness: self.name().to_owned(),
            id,
        })
    }
}

/// How long `check` waits for a running page server to answer.
const PAGE_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(5);

pub(crate) fn other_project(root: &Path, env: Env) -> Option<String> {
    let started = claude::started_in(env)?;
    (!root.starts_with(&started)).then(|| format!(
        "Claude Code started in {}, outside this golf project. golf setup writes this project's Stop hook into {} because Claude Code reads hooks from its start folder. The hook acts only for this golf project.",
        started.display(), claude::settings_file(&started).display()
    ))
}

/// Whether this command's network is not Claude Code's own, as in Claude Code's sandbox on Linux;
/// `None` where that cannot be told.
pub(crate) fn sandboxed(env: Env) -> Option<bool> {
    if !cfg!(target_os = "linux") {
        return None;
    }
    let pid = env("CLAUDE_PID")?;
    let mine = network()?;
    match std::fs::read_link(format!("/proc/{pid}/ns/net")) {
        Ok(theirs) => Some(Path::new(&mine) != theirs),
        // A sandbox with its own processes does not show Claude Code's.
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Some(true),
        Err(_) => None,
    }
}

/// This process's network namespace, such as `net:[4026531840]`. `None` where the system has none.
/// Processes in different namespaces do not share 127.0.0.1.
pub(crate) fn network() -> Option<String> {
    let link = std::fs::read_link("/proc/self/ns/net").ok()?;
    Some(link.to_string_lossy().into_owned())
}

/// The user's home folder: `HOME`; on Windows `USERPROFILE` first, as Codex takes it there, and
/// `HOME` only where that is not set. Empty values count as not set.
pub(crate) fn home(env: Env) -> Option<PathBuf> {
    home_on(env, cfg!(windows))
}

fn home_on(env: Env, windows: bool) -> Option<PathBuf> {
    let names: &[&str] = match windows {
        true => &["USERPROFILE", "HOME"],
        false => &["HOME"],
    };
    names
        .iter()
        .find_map(|name| env(name).filter(|value| !value.is_empty()))
        .map(PathBuf::from)
}

/// The variables [`home`] reads, as messages name them.
const HOME_VARIABLES: &str = if cfg!(windows) {
    "USERPROFILE nor HOME"
} else {
    "HOME"
};

fn codex_home_of(env: Env) -> Option<PathBuf> {
    env("CODEX_HOME")
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .or_else(|| home(env).map(|home| home.join(".codex")))
}

/// The name, in what a live check found, of how golf knows that a Codex session's commands run on
/// a remote workspace.
pub(crate) const REMOTE: &str = "remote_workspace";

/// Codex's folder where this machine has none, on Linux. golf then takes Codex to run on another
/// machine and only its commands to run here, as in ChatGPT Cowork. `None` where the folder is
/// here, golf cannot look, or the system is another: Codex keeps its folder elsewhere there.
pub(crate) fn codex_elsewhere(env: Env) -> Option<PathBuf> {
    if !cfg!(target_os = "linux") {
        return None;
    }
    codex_home_of(env)
        .filter(|home| matches!(home.metadata(), Err(e) if e.kind() == io::ErrorKind::NotFound))
}

pub(crate) fn remote_workspace(home: &Path) -> String {
    format!(
        "Codex has no folder on this machine ({}), so golf takes this session to run its commands \
         on a remote workspace, as ChatGPT Cowork does: Codex runs elsewhere, and the user's \
         browser cannot reach the live page here",
        home.display()
    )
}

/// Why the commands of this Codex session run on another computer than the user's browser: golf
/// finds no Codex folder here, or the agent reported it with `golf setup --check live=remote`.
pub(crate) fn remote_codex(root: &Path, env: Env) -> Option<String> {
    if Harness::detect(env) != Harness::Codex {
        return None;
    }
    codex_elsewhere(env)
        .map(|home| remote_workspace(&home))
        .or_else(|| {
            crate::setup::reported_remote(root, env).then(|| {
                "the agent reported that this Codex session runs its commands on a remote \
                 workspace, as ChatGPT Work does"
                    .to_owned()
            })
        })
}

/// Why no idle Claude Code session waits to be woken: print or SDK mode, which an entry point that
/// starts `sdk-` shows. Every other entry point has a session that waits.
pub(crate) fn unattended(env: Env) -> Option<String> {
    env("CLAUDE_CODE_ENTRYPOINT")
        .filter(|entry| entry.starts_with("sdk-"))
        .map(|_| {
            "Claude Code runs in print or SDK mode here: the page cannot wake this session. Commands still report to the page; read replies with golf live status or messages in chat"
                .to_owned()
        })
}

/// The route to the Codex thread golf runs in. The error's kind is `PermissionDenied` where a
/// sandbox refuses Codex's sockets.
pub(crate) fn codex_route(env: Env) -> io::Result<codex::Route> {
    let unset = |what: &str| io::Error::new(io::ErrorKind::NotFound, format!("{what} is not set"));
    let thread = env("CODEX_THREAD_ID")
        .filter(|thread| !thread.is_empty())
        .ok_or_else(|| unset("CODEX_THREAD_ID"))?;
    let home = codex_home_of(env)
        .ok_or_else(|| unset(&format!("neither CODEX_HOME nor {HOME_VARIABLES}")))?;
    if let Some(folder) = codex_elsewhere(env) {
        return Err(io::Error::new(
            io::ErrorKind::NotFound,
            remote_workspace(&folder),
        ));
    }
    codex::probe(&home, &thread)
}

/// What stops the Claude Code session wake for `root`, with its version as `read`; empty where
/// nothing does.
fn claude_missing(
    root: &Path,
    exe: &Path,
    env: Env,
    read: io::Result<claude::Version>,
) -> Vec<String> {
    let mut missing = claude::supported(read)
        .err()
        .map(|e| e.to_string())
        .into_iter()
        .chain(unattended(env))
        .collect::<Vec<_>>();
    if unattended(env).is_some() {
        return missing;
    }
    let settings = claude::settings_file(&claude::hook_root(root, env));
    for event in ["Stop", "UserPromptSubmit"] {
        match claude::installed(&claude::hook_root(root, env), root, event) {
            Ok(Some(hook)) if hook == claude::hook_entry_for(exe, root, event) => {}
            Ok(Some(_)) => missing.push(format!(
                "the {event} hook in {} runs another golf than this one; run golf setup",
                settings.display()
            )),
            Ok(None) => missing.push(format!(
                "the {event} hook is not in {}; run golf setup",
                settings.display()
            )),
            Err(e) => missing.push(format!("reading {}: {e}", settings.display())),
        }
    }
    missing
}

/// The session golf runs in, and how the page reaches it; `None` outside an agent's shell.
pub(crate) fn agent(root: &Path, exe: &Path, env: Env) -> Option<Agent> {
    let harness = Harness::detect(env);
    let session = harness.session(env)?;
    let mut codex_home = None;
    let (route, reason) = match harness {
        Harness::ClaudeCode => {
            let missing = claude_missing(root, exe, env, claude::version(env));
            match missing.is_empty() {
                true => (Some(Route::ClaudeHook), None),
                false => (None, Some(missing.join("; "))),
            }
        }
        Harness::Codex => match codex_route(env) {
            Ok(route) => (Some(Route::Codex(route)), None),
            Err(e) => {
                // A sandbox refused Codex's sockets here: the live process may still reach them.
                if e.kind() == io::ErrorKind::PermissionDenied {
                    codex_home = codex_home_of(env);
                }
                (None, Some(e.to_string()))
            }
        },
        Harness::ClaudeRemote => (
            None,
            Some(
                "this Claude session runs remotely: the user's browser cannot reach its local \
                 page, and a Stop hook would hold the turn open"
                    .to_owned(),
            ),
        ),
        Harness::Unknown => return None,
    };
    Some(Agent {
        session,
        route,
        reason,
        codex_home,
        process: env("CLAUDE_PID").filter(|_| harness == Harness::ClaudeCode),
    })
}

/// The checks for the page and its wake in this session, measured here. `ok` is whether every
/// check passed; the first `golf live open` still has to confirm the wake.
pub(crate) fn check(root: &Path, exe: &Path, env: Env) -> Value {
    let harness = Harness::detect(env);
    let mut missing = Vec::new();
    let mut warnings = Vec::new();
    let mut found = serde_json::Map::new();
    if !cfg!(any(target_os = "linux", windows)) {
        missing.push("golf live supports Linux and Windows in this release".to_owned());
    }
    let tcp = std::net::TcpListener::bind(("127.0.0.1", 0));
    if let Err(e) = &tcp {
        warnings.push(format!(
            "cannot listen on 127.0.0.1: {e}; the file queue or Unix socket may still work"
        ));
    }
    if sandboxed(env) == Some(true) {
        warnings.push("this command has a private network; start golf live open here and use its command routes".to_owned());
    }
    // A listen in this command proves nothing for the next one: reach a page server another
    // command started, where one runs.
    let served = super::http::served(&crate::project::Project::new(root).out());
    let (page, route_errors) = if served {
        super::client::Page::find_with_failures(root)
    } else {
        (None, Vec::new())
    };
    if served && page.is_none() {
        missing.push(format!(
            "the project's live process runs but no command route is reachable: {}",
            route_errors.join("; ")
        ));
        found.insert("route_failures".into(), json!(route_errors));
        found.insert("page_server".into(), json!("not reached"));
    }
    if let Some(page) = &page {
        found.insert("route_used".into(), json!(page.route()));
        found.insert("route_failures".into(), json!(page.failures()));
        if let Some(note) = super::client::route_note(page.route(), page.failures()) {
            found.insert("route_note".into(), json!(note));
        }
        let status = json!({"request": "status", "session": null});
        let reached = match page.request(&status, PAGE_TIMEOUT) {
            Ok(_) => "reached".to_owned(),
            Err(e)
                if e.kind() != std::io::ErrorKind::InvalidInput
                    && e.kind() != std::io::ErrorKind::Unsupported =>
            {
                missing.push(format!(
                    "the project's live process runs but this command cannot reach its command routes ({e}); start it where commands run"
                ));
                "not reached".to_owned()
            }
            Err(e) => format!("answered: {e}"),
        };
        found.insert("page_server".into(), json!(reached));
    }
    if cfg!(windows) && harness == Harness::ClaudeCode {
        warnings.push(claude::WINDOWS_SANDBOX.to_owned());
    }
    let set = |name: &str| env(name).is_some_and(|v| !v.is_empty());
    if Harness::claude_marker(env) && set("CODEX_THREAD_ID") {
        warnings
            .push("Claude and Codex session markers are both present; choose --harness".to_owned());
    }
    if harness == Harness::ClaudeCode {
        match claude::started_in(env) {
            Some(started) => {
                found.insert(
                    claude::STARTED_IN.into(),
                    json!(started.display().to_string()),
                );
            }
            None => warnings.push(claude::FOLDER_UNREAD.to_owned()),
        }
    }
    if let Some(reason) = remote_codex(root, env).or_else(|| access_reason(env).map(str::to_owned))
    {
        warnings.push(format!(
            "{reason}: the user's browser may not reach http://127.0.0.1 here; check whether the page loads"
        ));
    }
    match harness {
        Harness::ClaudeCode => {
            let read = claude::version(env);
            if let Ok(version) = &read {
                found.insert("claude_code_version".into(), json!(version.number));
                found.insert("claude_code_binary_from".into(), json!(version.binary_from));
            }
            missing.extend(claude_missing(root, exe, env, read));
            let settings_root = claude::hook_root(root, env);
            found.insert("hook_settings".into(), json!(claude::settings_file(&settings_root)));
            if let Some(note) = other_project(root, env) {
                warnings.push(note);
            }
            if unattended(env).is_none() {
                match claude::writable(&settings_root) {
                Ok(()) => {}
                    Err(e) => missing.push(format!(
                        "cannot write {}: {e}",
                        claude::settings_file(&settings_root).display()
                    )),
                }
                let session = env("CLAUDE_CODE_SESSION_ID").unwrap_or_default();
                match claude::dry_run(root, exe, &format!("check-{session}")) {
                    Ok(0) => {}
                    Ok(code) => missing.push(format!(
                        "the hook exited {code} for a session with no page; it must exit 0"
                    )),
                    Err(e) => missing.push(format!("running the hook: {e}")),
                }
            }
        }
        Harness::Codex => {
            let agent = agent(root, exe, env);
            if let Some(Route::Codex(route)) = agent.as_ref().and_then(|a| a.route.as_ref()) {
                found.insert("route".into(), json!(route.name()));
                found.insert("codex_version".into(), json!(route.version));
                warnings.extend(route.untested().map(|untested| {
                    format!("{untested}; its probe passed here, so golf uses the route")
                }));
                warnings.push(
                    "the Codex route uses Codex's internal protocol and is experimental".to_owned(),
                );
            }
            missing.extend(agent.and_then(|a| a.reason));
        }
        Harness::ClaudeRemote | Harness::Unknown => missing.extend(
            agent(root, exe, env)
                .and_then(|a| a.reason)
                .or_else(|| {
                    Some("not run by Claude Code or Codex on this computer, so nothing can wake the agent".to_owned())
                }),
        ),
    }
    let route = page.and_then(|page| {
        page.request(&json!({"request": "status", "session": null}), PAGE_TIMEOUT)
            .ok()
    });
    json!({
        "command_routes": route.as_ref().map(|s| &s["command_routes"]),
        "command_transport": if route.is_some() { "reached" } else if served { "unreachable" } else { "not running" },
        "page_access": route.as_ref().map_or(if tcp.is_ok() { "unknown" } else { "unavailable" }, |s| s["page_access"].as_str().unwrap_or("unavailable")),
        "url": route.as_ref().map(|s| &s["url"]),
        "public_url": route.as_ref().map(|s| &s["public_url"]),
        "wake": route.as_ref().map(|s| &s["wake"]),
        "ok": missing.is_empty(),
        "harness": harness.name(),
        "session": harness.session(env).map(|s| s.id),
        "binary": exe,
        "missing": missing,
        "warnings": warnings,
        "found": found,
        "note": "These are the prerequisites. The wake is confirmed only when the user opens the page from golf live open and the agent answers the event it gets.",
    })
}

/// Why the user's browser may not reach a page on 127.0.0.1 here, the nearest cause first: a
/// separate network for this command hides the page even from a browser on the same computer, then
/// a container, then an SSH or remote session.
pub(crate) fn access_reason(env: Env) -> Option<&'static str> {
    if sandboxed(env) == Some(true) {
        Some("golf detected a separate network namespace for this command")
    } else if Path::new("/.dockerenv").exists() {
        Some("golf runs in a container")
    } else if env("SSH_CONNECTION").is_some() || Harness::detect(env) == Harness::ClaudeRemote {
        Some("golf runs over SSH or remotely")
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn env<'a>(pairs: &'a [(&'a str, &'a str)]) -> impl Fn(&str) -> Option<String> + 'a {
        move |name| {
            pairs
                .iter()
                .find(|(key, _)| *key == name)
                .map(|(_, value)| (*value).to_owned())
        }
    }

    #[test]
    fn the_harness_comes_from_the_environment() {
        let cases: &[(&[(&str, &str)], Harness)] = &[
            (&[("CLAUDE_CODE_SESSION_ID", "s")], Harness::ClaudeCode),
            (
                &[
                    ("CLAUDE_CODE_SESSION_ID", "s"),
                    ("CLAUDE_CODE_REMOTE", "true"),
                ],
                Harness::ClaudeRemote,
            ),
            (&[("CLAUDE_CODE_REMOTE", "true")], Harness::ClaudeRemote),
            (
                &[("CLAUDE_CODE_ENTRYPOINT", "remote_cowork")],
                Harness::ClaudeRemote,
            ),
            (
                &[("CLAUDE_CODE_SESSION_ORIGIN", "claude_ai_chat")],
                Harness::ClaudeRemote,
            ),
            (
                &[
                    ("CLAUDE_CODE_REMOTE", "false"),
                    ("CLAUDE_CODE_SESSION_ID", "s"),
                ],
                Harness::Unknown,
            ),
            (
                &[
                    ("CLAUDE_CODE_REMOTE", "unexpected"),
                    ("CODEX_THREAD_ID", "t"),
                ],
                Harness::Unknown,
            ),
            (
                &[("CLAUDE_CODE_REMOTE", ""), ("CLAUDE_CODE_SESSION_ID", "s")],
                Harness::ClaudeCode,
            ),
            (
                &[("CLAUDE_CODE_SESSION_ID", "s"), ("CODEX_THREAD_ID", "t")],
                Harness::Unknown,
            ),
            (
                &[("CLAUDE_CODE_REMOTE", "true"), ("CODEX_THREAD_ID", "t")],
                Harness::Unknown,
            ),
            (
                &[
                    ("CLAUDE_CODE_ENTRYPOINT", "remote_cowork"),
                    ("CODEX_THREAD_ID", "t"),
                ],
                Harness::Unknown,
            ),
            (&[("CODEX_THREAD_ID", "t")], Harness::Codex),
            (&[("CODEX_THREAD_ID", "")], Harness::Unknown),
            (&[], Harness::Unknown),
        ];
        for (pairs, expected) in cases {
            assert_eq!(Harness::detect(&env(pairs)), *expected, "{pairs:?}");
        }
    }

    #[test]
    fn hook_check_reports_a_missing_prompt_hook() {
        let root = std::env::temp_dir().join(format!("golf-hook-check-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join(".claude")).expect("create settings folder");
        let exe = Path::new("/golf");
        std::fs::write(
            claude::settings_file(&root),
            serde_json::json!({"hooks":{
                "Stop":[{"hooks":[claude::hook_entry_for(exe, &root, "Stop")]}]
            }})
            .to_string(),
        )
        .expect("write Stop hook");
        let found = claude_missing(
            &root,
            exe,
            &env(&[]),
            Ok(claude::Version {
                number: "2.1.325".into(),
                binary_from: "FROM_PATH",
            }),
        );
        assert_eq!(
            found,
            [format!(
                "the UserPromptSubmit hook is not in {}; run golf setup",
                claude::settings_file(&root).display()
            )]
        );
        std::fs::remove_dir_all(root).expect("remove settings folder");
    }

    #[test]
    fn claude_app_session_uses_the_remote_route() {
        let pairs = [
            ("CLAUDECODE", "1"),
            ("CLAUDE_CODE_REMOTE", "true"),
            ("CLAUDE_CODE_ENTRYPOINT", "remote_cowork"),
            ("CLAUDE_CODE_SESSION_ORIGIN", "claude_ai_chat"),
            ("CLAUDE_CODE_SESSION_ID", "app-session"),
            ("UV_NATIVE_TLS", "true"),
        ];
        assert_eq!(Harness::detect(&env(&pairs)), Harness::ClaudeRemote);
        assert_eq!(
            Harness::detect(&env(&pairs))
                .session(&env(&pairs))
                .expect("remote session")
                .id,
            "app-session"
        );
        assert_eq!(
            Harness::detect(&env(&[("CLAUDECODE", "1"), ("UV_NATIVE_TLS", "true")])),
            Harness::Unknown
        );
    }

    #[test]
    fn windows_takes_the_home_folder_from_userprofile() {
        let profile = [("USERPROFILE", r"C:\Users\a")];
        assert_eq!(
            home_on(&env(&profile), true),
            Some(PathBuf::from(r"C:\Users\a"))
        );
        assert_eq!(home_on(&env(&profile), false), None);
        let both = [("USERPROFILE", r"C:\Users\a"), ("HOME", "/home/a")];
        assert_eq!(
            home_on(&env(&both), true),
            Some(PathBuf::from(r"C:\Users\a"))
        );
        assert_eq!(home_on(&env(&both), false), Some(PathBuf::from("/home/a")));
        let shell = [("USERPROFILE", ""), ("HOME", "/c/Users/a")];
        assert_eq!(
            home_on(&env(&shell), true),
            Some(PathBuf::from("/c/Users/a"))
        );
        assert_eq!(home_on(&env(&[]), true), None);
    }

    #[test]
    fn only_print_and_sdk_mode_have_no_session_that_waits() {
        let cases: [(&[(&str, &str)], bool); 6] = [
            (&[("CLAUDE_CODE_ENTRYPOINT", "cli")], false),
            (&[("CLAUDE_CODE_ENTRYPOINT", "claude-vscode")], false),
            // The Claude desktop app's Code tab.
            (&[("CLAUDE_CODE_ENTRYPOINT", "claude-desktop")], false),
            (&[("CLAUDE_CODE_ENTRYPOINT", "sdk-py")], true),
            (&[("CLAUDE_CODE_ENTRYPOINT", "sdk-cli")], true),
            (&[], false),
        ];
        for (pairs, expected) in cases {
            assert_eq!(unattended(&env(pairs)).is_some(), expected, "{pairs:?}");
        }
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_codex_session_with_no_codex_folder_on_the_machine_is_taken_to_run_elsewhere() {
        let here = std::env::temp_dir();
        let here = here.to_str().expect("a temporary folder with a plain name");
        let absent = std::env::temp_dir().join(format!("golf-no-codex-{}", std::process::id()));
        let named = absent.to_str().expect("a plain name");
        let elsewhere = |pairs: &[(&str, &str)]| codex_elsewhere(&env(pairs));
        assert_eq!(elsewhere(&[("CODEX_HOME", named)]), Some(absent.clone()));
        assert_eq!(elsewhere(&[("HOME", named)]), Some(absent.join(".codex")));
        assert_eq!(elsewhere(&[("CODEX_HOME", here), ("HOME", named)]), None);
        // An empty value is a variable that is not set.
        assert_eq!(elsewhere(&[("CODEX_HOME", ""), ("HOME", "")]), None);
        assert_eq!(elsewhere(&[]), None);

        let cowork = [("CODEX_THREAD_ID", "t"), ("CODEX_HOME", named)];
        let error = codex_route(&env(&cowork)).expect_err("no route from a remote workspace");
        assert_eq!(
            error.to_string(),
            format!(
                "Codex has no folder on this machine ({named}), so golf takes this session to run \
                 its commands on a remote workspace, as ChatGPT Cowork does: Codex runs \
                 elsewhere, and the user's browser cannot reach the live page here"
            )
        );
        let agent =
            agent(Path::new("/p"), Path::new("/bin/golf"), &env(&cowork)).expect("a Codex session");
        assert!(agent.route.is_none());
        assert_eq!(agent.reason, Some(remote_workspace(&absent)));
    }

    #[test]
    fn print_mode_and_remote_sessions_get_no_route() {
        let root = Path::new("/nonexistent/golf-project");
        let print = agent(
            root,
            Path::new("/bin/golf"),
            &env(&[
                ("CLAUDE_CODE_SESSION_ID", "s"),
                ("CLAUDE_CODE_ENTRYPOINT", "sdk-cli"),
            ]),
        )
        .expect("a Claude Code session");
        assert!(print.route.is_none());
        assert!(
            !print
                .reason
                .as_deref()
                .expect("a reason")
                .contains("run golf setup")
        );
        let checked = check(
            root,
            Path::new("/bin/golf"),
            &env(&[
                ("CLAUDE_CODE_SESSION_ID", "s"),
                ("CLAUDE_CODE_ENTRYPOINT", "sdk-cli"),
            ]),
        );
        assert!(
            checked["missing"]
                .as_array()
                .expect("missing list")
                .iter()
                .all(|m| !m.as_str().expect("text").contains("run golf setup"))
        );
        assert!(
            print
                .reason
                .expect("a reason")
                .contains("print or SDK mode")
        );
        let remote = agent(
            root,
            Path::new("/bin/golf"),
            &env(&[
                ("CLAUDE_CODE_SESSION_ID", "s"),
                ("CLAUDE_CODE_REMOTE", "true"),
            ]),
        )
        .expect("a remote session");
        assert_eq!(remote.session.harness, "claude-remote");
        assert!(remote.route.is_none());
        assert!(agent(root, Path::new("/bin/golf"), &env(&[])).is_none());
    }
}
