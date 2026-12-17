/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! A reminder to show supplied STEP models before analysis.

use std::fs;
use std::path::Path;
use std::time::Duration;

use golf_guidance::Profile;
use serde_json::Value;
use serde_json::json;

use crate::live::client;
use crate::page;
use crate::project::Project;
use crate::setup;
use crate::site;

pub(crate) fn reminder(root: &Path) -> Option<&'static str> {
    let source: toml::Value =
        toml::from_str(&fs::read_to_string(root.join("pyproject.toml")).ok()?).ok()?;
    if !source
        .get("tool")
        .and_then(|tool| tool.get("golf"))
        .and_then(|golf| golf.get("input_sha256"))
        .and_then(toml::Value::as_array)
        .is_some_and(|hashes| !hashes.is_empty())
    {
        return None;
    }
    let session = [
        "GOLF_PAGE_SESSION_ID",
        "CLAUDE_CODE_SESSION_ID",
        "CODEX_THREAD_ID",
    ]
    .into_iter()
    .find_map(|name| std::env::var(name).ok().filter(|value| !value.is_empty()));
    if page::recorded_for(&Project::new(root), session.as_deref()).unwrap_or(false)
        || site::recorded(root).is_some()
    {
        return None;
    }
    // A missing or unreadable live status is not evidence of a page. Keep the probe short.
    let live = client::Page::find_for_hook(root, Duration::from_millis(100)).and_then(|page| {
        page.request(
            &json!({"request":"status", "session": client::session()}),
            Duration::from_millis(100),
        )
        .ok()
    });
    if live.as_ref().is_some_and(|status| {
        status["same_session"] != false
            && status["last_displayed_models"]
                .as_array()
                .is_some_and(|models| !models.is_empty())
    }) {
        return None;
    }
    Some(wording(setup::current_profile(root, &|name| {
        std::env::var(name).ok()
    })))
}

pub(crate) fn mark_reply(root: &Path, operation: &str, reply: &mut Value) {
    let Some(message) = reminder(root) else {
        return;
    };
    if ["init", "build"].contains(&operation) {
        reply["next_required_step"] = json!(message);
    } else {
        match reply["warnings"].as_array_mut() {
            Some(warnings) => warnings.push(json!(message)),
            None => reply["warnings"] = json!([message]),
        }
    }
}

fn wording(profile: Option<Profile>) -> &'static str {
    match profile {
        Some(Profile::ClaudeArtifact) => {
            "Show the supplied models before analysis: run `golf page prepare`, publish the renderer stage, record the URL with `golf page record`, act on its `page` reply, and read the matching `model_shown` acknowledgement."
        }
        Some(Profile::ClaudeLive | Profile::CodexLive) => {
            "Show the supplied models before analysis: run `golf live open` as a background command, give the user its `stage_url`, and check `golf live status` for the current models and a ready renderer."
        }
        Some(Profile::CodexArtifact) => {
            "Show the supplied models before analysis on the approved ChatGPT Site: run `golf site init .`, deploy the Site, start `golf live open`, connect with `golf live site-connect`, and check `site_push` and the model on the deployed page. For a static Site, run `golf site snapshot .`, deploy, and check the page."
        }
        None => {
            "Show the supplied models before analysis: open the renderer stage for this session (a live stage, a Claude artifact or an approved Site, as the golf skill describes) and check that it shows them."
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn supplied_inputs_without_a_page_need_a_reminder_even_without_setup() {
        let folder = tempfile::tempdir().expect("temporary project");
        let config = folder.path().join("pyproject.toml");
        fs::write(&config, "[tool.golf]\ninput_sha256 = []\n").expect("empty inputs");
        assert_eq!(reminder(folder.path()), None);
        let mut init = json!({"project": folder.path()});
        mark_reply(folder.path(), "init", &mut init);
        assert_eq!(init, json!({"project": folder.path()}));
        fs::write(&config, "[tool.golf]\ninput_sha256 = ['one', 'two']\n")
            .expect("supplied inputs");
        assert_eq!(reminder(folder.path()), Some(wording(None)));
    }

    #[test]
    fn recorded_artifact_or_site_suppresses_the_reminder() {
        let folder = tempfile::tempdir().expect("temporary project");
        let root = folder.path();
        fs::write(root.join("pyproject.toml"), "[tool.golf]\ndefault = 'stand'\ninput_sha256 = ['one']\n[tool.golf.models]\nstand = 'build/stand'\n")
            .expect("supplied input");
        fs::create_dir_all(root.join(".golf/page")).expect("page directory");
        fs::write(
            root.join(".golf/page/state.json"),
            json!({
                "artifact_page":{"url":"https://claude.ai/artifact/x","audience":"private"},
                "generation":"g", "started_ms":0, "printed":0, "sends":0
            })
            .to_string(),
        )
        .expect("recorded URL");
        assert_eq!(reminder(root), None);
        fs::remove_file(root.join(".golf/page/state.json")).expect("remove URL");
        fs::write(
            root.join("golf-site.json"),
            json!({
                "project_id":"appgprj_1", "name":"project"
            })
            .to_string(),
        )
        .expect("recorded Site");
        assert_eq!(reminder(root), None);
    }

    #[test]
    fn profile_selects_only_the_wording_and_warnings_are_appended() {
        assert!(wording(Some(Profile::ClaudeArtifact)).contains("golf page record"));
        assert!(wording(Some(Profile::ClaudeLive)).contains("golf live open"));
        assert_eq!(
            wording(Some(Profile::CodexLive)),
            wording(Some(Profile::ClaudeLive))
        );
        assert!(wording(Some(Profile::CodexArtifact)).contains("approved ChatGPT Site"));
        assert!(wording(None).contains("as the golf skill describes"));
        let folder = tempfile::tempdir().expect("temporary project");
        fs::write(
            folder.path().join("pyproject.toml"),
            "[tool.golf]\ninput_sha256 = ['one']\n",
        )
        .expect("supplied input");
        let mut init = json!({"project": folder.path(), "default":"stand"});
        mark_reply(folder.path(), "init", &mut init);
        assert_eq!(init["next_required_step"], wording(None));
        assert_eq!(init["default"], "stand");
        let mut built = json!({"model":"build/stand", "fingerprint":"saved"});
        mark_reply(folder.path(), "build", &mut built);
        assert_eq!(built["next_required_step"], wording(None));
        assert_eq!(built["fingerprint"], "saved");
        let mut reply = json!({"warnings":["existing warning"], "passed":false});
        for operation in ["analyse", "features", "compare_assemblies"] {
            mark_reply(folder.path(), operation, &mut reply);
        }
        assert_eq!(
            reply["warnings"],
            json!([
                "existing warning",
                wording(None),
                wording(None),
                wording(None)
            ])
        );
        assert_eq!(reply["passed"], false);
    }
}
