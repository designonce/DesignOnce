/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! The table at the end of `golf setup`: each feature, whether this session has it, and for a
//! feature it lacks, why and which kind of session has it. golf builds the table from its own
//! results, so the agent shows it to the user as it is.

use golf_guidance::CHATGPT_CHAT_NOTE;

use super::Check;
use super::Kind;
use super::Outcome;
use super::State;
use crate::live::harness;

/// What golf tells the user about a harness. The words for every harness are here.
pub(super) struct Words {
    /// Why the harness has no live page. Empty where golf has a live check for the harness: the
    /// check gives the reason.
    pub no_live: &'static str,
    /// How the user gets the live page, from a session of this harness that has none; see
    /// `live_from_here`.
    pub live_from_here: &'static str,
    /// What the table calls the pages the harness publishes.
    pub pages: &'static str,
    /// How the user gets published pages, from a session of this harness that has none.
    pub pages_from_here: &'static str,
    /// Said before anything else, and with the table, where golf should not be used in the harness.
    pub warning: Option<&'static str>,
}

const OPEN_CLAUDE_CODE: &str = "For the live page, open Claude Code in the desktop app or the CLI, \
                                and run /design-once there.";
const REDO: &str = "Once this is fixed, ask for `golf setup --redo`.";
// golf on a remote workspace does not know the system of the user's own computer.
const OPEN_CODEX: &str = "For the live page, open Codex in the desktop app or the CLI on your own \
                          computer, and run /design-once again there: what setup installed here \
                          is not on it. With Codex the live page needs Linux; on Windows, use \
                          Claude Code.";
// What the user reads in place of the check's reason, which is for the agent.
const IN_THE_CLOUD: &str = "golf takes this session's commands to run on a computer in the cloud, \
                            as in ChatGPT Cowork, and not on yours: your browser cannot open a \
                            live page on that computer";

/// What to tell the user in place of the live check's reason, where there is such a sentence.
pub(super) fn for_the_user(check: Option<&Check>) -> Option<&'static str> {
    check
        .is_some_and(|check| check.found.contains_key(harness::REMOTE))
        .then_some(IN_THE_CLOUD)
}

pub(super) fn live_from_here(kind: Kind, check: Option<&Check>, windows: bool) -> &'static str {
    match for_the_user(check) {
        Some(_) => OPEN_CODEX,
        None => kind.words(windows).live_from_here,
    }
}

impl Kind {
    /// `windows` is whether golf runs on Windows, where Codex has no live page in this release.
    pub(super) fn words(self, windows: bool) -> Words {
        match self {
            Self::ClaudeCode => Words {
                no_live: "",
                live_from_here: "Once this is fixed, ask for `golf setup --redo` to try the live \
                                 page again.",
                pages: "Artifact pages",
                pages_from_here: REDO,
                warning: None,
            },
            Self::ClaudeRemote => Words {
                no_live: "Remote Claude sessions run in the cloud, where a page cannot wake the \
                          agent.",
                live_from_here: OPEN_CLAUDE_CODE,
                pages: "Artifact pages",
                pages_from_here: REDO,
                warning: None,
            },
            // Also ChatGPT Cowork, which has Site pages and no live page: asked on 2026-11-19,
            // its agent said it runs as Codex inside ChatGPT Work Mode, on a shared Linux
            // workspace with a shell.
            Self::Codex => Words {
                no_live: "",
                live_from_here: match windows {
                    true => {
                        "On Windows, open Claude Code in the desktop app or the CLI for the live \
                         page, and run /design-once there."
                    }
                    false => {
                        "In Codex, once this is fixed, ask for `golf setup --redo`. From ChatGPT \
                         Cowork, open Codex in the desktop app or the CLI and run /design-once \
                         again there: Codex has its own skills."
                    }
                },
                pages: "Site pages",
                pages_from_here: "Site pages need the Sites plugin. Once this is fixed, ask for \
                                  `golf setup --redo`.",
                warning: None,
            },
            Self::OpenaiChat => Words {
                no_live: "A page cannot wake the agent in ChatGPT Chat.",
                live_from_here: match windows {
                    true => {
                        "For the live page on Windows, use Claude Code in the desktop app or the \
                         CLI."
                    }
                    false => "For the live page, use Codex in the desktop app or the CLI.",
                },
                pages: "Site pages",
                pages_from_here: "Use Codex or ChatGPT Cowork.",
                warning: Some(CHATGPT_CHAT_NOTE),
            },
            Self::Other => Words {
                no_live: "golf knows no way for a page to wake this agent.",
                live_from_here: match windows {
                    true => {
                        "For the live page on Windows, use Claude Code in the desktop app or the \
                         CLI."
                    }
                    false => {
                        "For the live page, use Claude Code or Codex, in the desktop app or the \
                         CLI."
                    }
                },
                pages: "Published pages",
                pages_from_here: "For pages, use a Claude or Codex session.",
                warning: None,
            },
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Has {
    Yes,
    No,
    /// golf did not check, or could not finish its check.
    NotChecked,
}

impl Has {
    fn words(self) -> &'static str {
        match self {
            Self::Yes => "yes",
            Self::No => "no",
            Self::NotChecked => "not checked",
        }
    }
}

struct Row {
    feature: &'static str,
    has: Has,
    note: String,
}

/// The most characters of a check's reason the table shows; the reply's `checks` have all of it.
const REASON_LENGTH: usize = 140;

/// `reason` with a capital in front, but for golf's own name, as whole sentences of at most
/// `REASON_LENGTH` characters; a first sentence longer than that is cut at a word.
fn brief(reason: &str) -> String {
    let reason = reason.trim().trim_end_matches('.');
    let mut letters = reason.chars();
    let reason = match letters.next() {
        Some(first) if !reason.starts_with("golf ") => {
            first.to_uppercase().chain(letters).collect::<String>()
        }
        _ => reason.to_owned(),
    };
    let Some((limit, _)) = reason.char_indices().nth(REASON_LENGTH) else {
        return format!("{reason}.");
    };
    let head = &reason[..limit];
    match (head.rfind(". "), head.rfind(char::is_whitespace)) {
        (Some(end), _) => head[..=end].to_owned(),
        (None, Some(space)) => format!("{}...", head[..space].trim_end_matches([',', ';', ':'])),
        (None, None) => format!("{head}..."),
    }
}

fn live_row(kind: Kind, state: &State, folder_read: bool, windows: bool) -> Row {
    let words = kind.words(windows);
    let check = state.checks.get("live");
    let reason = match for_the_user(check) {
        Some(said) => format!("{said}."),
        None => check
            .and_then(|check| check.reason.as_deref())
            .map(brief)
            .unwrap_or_default(),
    };
    let from_here = live_from_here(kind, check, windows);
    let (has, note) = match check.map(|check| check.result) {
        Some(Outcome::Confirmed) => (
            Has::Yes,
            "Confirmed: the page reached the agent.".to_owned(),
        ),
        Some(Outcome::Candidate) => (
            Has::Yes,
            match kind == Kind::ClaudeCode && !folder_read {
                true => {
                    "Not confirmed yet: its checks passed, but golf could not read the folder \
                     Claude Code started in. The first page you open confirms it."
                }
                false => {
                    "Not confirmed yet: its checks passed, and the first page you open confirms \
                     it."
                }
            }
            .to_owned(),
        ),
        Some(Outcome::Unchecked) => (Has::NotChecked, format!("{reason} {from_here}")),
        Some(_) => (Has::No, format!("{reason} {from_here}")),
        None => (Has::No, format!("{} {from_here}", words.no_live)),
    };
    let advisory = check
        .filter(|_| has == Has::Yes)
        .and_then(|check| check.advisory.as_deref());
    Row {
        feature: "Live page (what you do on it starts the agent's next turn)",
        has,
        note: match advisory {
            Some(advisory) => format!("{note} {advisory}"),
            None => note,
        },
    }
}

/// `live` is whether the session has the live page: its skills then have no steps to publish a
/// page, whatever an earlier session's check found.
fn pages_row(kind: Kind, state: &State, live: bool, windows: bool) -> Row {
    let words = kind.words(windows);
    let check = state.checks.get("artifact");
    let result = check.map(|check| check.result);
    let (has, note) = match (kind.artifact_profile(), result) {
        _ if live => (
            Has::NotChecked,
            "golf checks and uses this only where there is no live page.".to_owned(),
        ),
        (Some(_), Some(Outcome::Passed)) => (
            Has::Yes,
            match kind {
                Kind::ClaudeCode | Kind::ClaudeRemote => {
                    "The artifact live page shows CAD updates. \
                    What you write on it does not reach the agent; reply in chat. Review and spin \
                    pages are snapshots."
                }
                _ => {
                    "Snapshots: what you write on a page does not reach the agent; copy it into \
                      the chat."
                }
            }
            .to_owned(),
        ),
        (Some(_), Some(Outcome::Failed)) => (
            Has::No,
            format!(
                "{} {}",
                check
                    .and_then(|check| check.reason.as_deref())
                    .map(brief)
                    .unwrap_or_default(),
                words.pages_from_here
            ),
        ),
        (Some(_), _) => (Has::NotChecked, "golf did not run this check.".to_owned()),
        (None, _) if kind == Kind::OpenaiChat => (
            Has::No,
            format!("ChatGPT Chat cannot use Sites. {}", words.pages_from_here),
        ),
        (None, _) => (
            Has::NotChecked,
            format!(
                "golf has no check for this host's pages. {}",
                words.pages_from_here
            ),
        ),
    };
    Row {
        feature: words.pages,
        has,
        note,
    }
}

/// `outside` is whether this command ran outside the harness's sandbox, where golf can tell.
fn sandbox_row(kind: Kind, live: bool, outside: Option<bool>) -> Row {
    let (has, note) = match (live, outside) {
        (false, _) => (Has::NotChecked, "Only the live page needs it."),
        (true, Some(true)) => (
            Has::Yes,
            "Start golf live open where commands run; check page access separately.",
        ),
        (true, Some(false)) => (
            Has::No,
            "This command ran in a private network. Start golf live open here; the page may not be accessible to the user's browser.",
        ),
        (true, None) if kind == Kind::Codex => (
            Has::NotChecked,
            "golf cannot tell whether Codex sandboxes its commands; start golf live open where commands run.",
        ),
        (true, None) => (
            Has::NotChecked,
            "golf cannot tell here whether a sandbox is on; live status reports command routes and page access separately.",
        ),
    };
    Row {
        feature: "golf runs outside the sandbox",
        has,
        note: note.to_owned(),
    }
}

/// A table cell: one line, with the characters Markdown would take as its own escaped.
fn cell(text: &str) -> String {
    text.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .replace('\\', "\\\\")
        .replace('|', "\\|")
}

/// The table for a harness whose setup is complete, in Markdown, with the harness's warning in
/// front where it has one. `outside_sandbox` is whether this command ran outside the harness's
/// sandbox, where golf can tell. `folder_read` is whether golf read the folder Claude Code started
/// in.
pub(super) fn summary(
    kind: Kind,
    state: &State,
    outside_sandbox: Option<bool>,
    folder_read: bool,
    windows: bool,
) -> String {
    let live = matches!(
        state.check("live"),
        Some(Outcome::Candidate | Outcome::Confirmed)
    );
    let run = Row {
        feature: "Runs golf scripts",
        has: match state.check("run") {
            Some(Outcome::Passed) => Has::Yes,
            Some(_) => Has::No,
            None => Has::NotChecked,
        },
        note: String::new(),
    };
    let rows = [
        run,
        match &state.hosted_feed {
            Some(feed) => Row {
                feature: "Hosted CAD activity",
                has: if feed.result == "unavailable" {
                    Has::No
                } else {
                    Has::Yes
                },
                note: match feed.result.as_str() {
                    "verified" => "Live CAD updates are connected. Reply in chat.",
                    "snapshot_only" => "Published snapshots show progress. Reply in chat.",
                    _ => "Activity publication failed. Reply in chat.",
                }
                .to_owned(),
            },
            None => live_row(kind, state, folder_read, windows),
        },
        pages_row(kind, state, live, windows),
        sandbox_row(kind, live, outside_sandbox),
    ];
    let warning = kind
        .words(windows)
        .warning
        .map(|warning| format!("**{warning}**\n\n"))
        .unwrap_or_default();
    rows.iter().fold(
        format!("{warning}| Feature | This session | Notes |\n| --- | --- | --- |\n"),
        |table, row| {
            table
                + &format!(
                    "| {} | {} | {} |\n",
                    row.feature,
                    row.has.words(),
                    cell(&row.note)
                )
        },
    )
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use super::super::Check;
    use super::*;

    /// A complete state with these checks.
    fn state(checks: &[(&str, Check)]) -> State {
        State {
            checks: checks
                .iter()
                .map(|(name, check)| ((*name).to_owned(), check.clone()))
                .collect::<BTreeMap<_, _>>(),
            complete: true,
            ..State::default()
        }
    }

    fn passed() -> Check {
        Check::new(Outcome::Passed, None)
    }

    /// The row whose feature starts with `feature`: whether the session has it, and the note.
    fn row(table: &str, feature: &str) -> (String, String) {
        let line = table
            .lines()
            .find(|line| line.starts_with(&format!("| {feature}")))
            .unwrap_or_else(|| panic!("no row {feature} in {table}"));
        let cells = line.trim_matches('|').split(" | ").collect::<Vec<_>>();
        (cells[1].trim().to_owned(), cells[2].trim().to_owned())
    }

    #[test]
    fn a_long_reason_is_cut_at_a_sentence_or_else_at_a_word() {
        assert_eq!(
            brief("no route to this thread."),
            "No route to this thread."
        );
        let sentences = format!("{}. the page reaches {}", "a".repeat(80), "b ".repeat(60));
        assert_eq!(brief(&sentences), format!("A{}.", "a".repeat(79)));
        let cut = brief(&"word ".repeat(40));
        assert_eq!(cut, format!("W{}...", &"word ".repeat(28).trim_end()[1..]));
        assert_eq!(cut.chars().count(), REASON_LENGTH + 2);
        assert_eq!(
            cell("cannot write C:\\p\\.claude | b\n  c"),
            "cannot write C:\\\\p\\\\.claude \\| b c"
        );
    }

    #[test]
    fn the_live_row_follows_the_live_check() {
        let advisory = "golf has not been tested with Codex 0.170.0; it passed its checks here.";
        let live = |result, windows| {
            let check = Check {
                advisory: Some(advisory.to_owned()),
                ..Check::new(result, None)
            };
            let table = summary(
                Kind::Codex,
                &state(&[("run", passed()), ("live", check)]),
                None,
                true,
                windows,
            );
            row(&table, "Live page")
        };
        assert_eq!(
            live(Outcome::Confirmed, false),
            (
                "yes".to_owned(),
                format!("Confirmed: the page reached the agent. {advisory}")
            )
        );
        assert_eq!(
            live(Outcome::Candidate, false),
            (
                "yes".to_owned(),
                format!(
                    "Not confirmed yet: its checks passed, and the first page you open confirms \
                     it. {advisory}"
                )
            )
        );
        // Claude Code, where golf could not read the folder the hook must be in.
        let claude = |folder_read: bool| {
            let check = Check::new(Outcome::Candidate, None);
            let table = summary(
                Kind::ClaudeCode,
                &state(&[("run", passed()), ("live", check)]),
                None,
                folder_read,
                false,
            );
            row(&table, "Live page").1
        };
        assert_eq!(
            claude(false),
            "Not confirmed yet: its checks passed, but golf could not read the folder Claude Code \
             started in. The first page you open confirms it."
        );
        assert_eq!(
            claude(true),
            "Not confirmed yet: its checks passed, and the first page you open confirms it."
        );
    }

    #[test]
    fn a_codex_session_on_a_remote_workspace_is_sent_to_codex_on_the_users_computer() {
        let live = |check: Check| {
            let table = summary(
                Kind::Codex,
                &state(&[("run", passed()), ("live", check), ("artifact", passed())]),
                None,
                true,
                false,
            );
            row(&table, "Live page")
        };
        let remote = Check {
            found: BTreeMap::from([(harness::REMOTE.to_owned(), "how golf knows".to_owned())]),
            ..Check::new(Outcome::Failed, Some("the reason for the agent".to_owned()))
        };
        assert_eq!(
            live(remote),
            ("no".to_owned(), format!("{IN_THE_CLOUD}. {OPEN_CODEX}"))
        );
        // Another failure of the live check keeps the words for a Codex that may be on this
        // computer.
        let failed = Check::new(Outcome::Failed, Some("not loaded".to_owned()));
        assert_eq!(
            live(failed),
            (
                "no".to_owned(),
                format!("Not loaded. {}", Kind::Codex.words(false).live_from_here)
            )
        );
    }

    #[test]
    fn on_windows_no_row_sends_the_user_to_codex_for_the_live_page() {
        let linux_only = "golf live cannot wake Codex on this system yet: the route is Linux only";
        let failed = Check::new(Outcome::Failed, Some(linux_only.to_owned()));
        let codex = summary(
            Kind::Codex,
            &state(&[("run", passed()), ("live", failed), ("artifact", passed())]),
            None,
            true,
            true,
        );
        assert_eq!(
            row(&codex, "Live page"),
            (
                "no".to_owned(),
                "golf live cannot wake Codex on this system yet: the route is Linux only. On \
                 Windows, open Claude Code in the desktop app or the CLI for the live page, and \
                 run /design-once there."
                    .to_owned()
            )
        );
        for kind in [Kind::OpenaiChat, Kind::Other] {
            let table = summary(kind, &state(&[("run", passed())]), None, true, true);
            let (has, note) = row(&table, "Live page");
            assert_eq!(has, "no");
            assert!(
                note.ends_with(
                    "For the live page on Windows, use Claude Code in the desktop app or the CLI."
                ),
                "{note}"
            );
            assert!(!note.contains("Codex"), "{note}");
        }
    }

    #[test]
    fn the_pages_row_says_which_session_has_pages() {
        let pages = |kind: Kind, checks: &[(&str, Check)]| {
            let table = summary(kind, &state(checks), None, true, false);
            row(&table, kind.words(false).pages)
        };
        let failed = Check::new(Outcome::Failed, Some("publication failed".to_owned()));
        assert_eq!(
            pages(
                Kind::ClaudeRemote,
                &[("run", passed()), ("artifact", failed)]
            ),
            (
                "no".to_owned(),
                "Publication failed. Once this is fixed, ask for `golf setup --redo`.".to_owned()
            )
        );
        assert_eq!(
            pages(
                Kind::ClaudeRemote,
                &[("run", passed()), ("artifact", passed())]
            ),
            (
                "yes".to_owned(),
                "The artifact live page shows CAD updates. What you write on it does not reach \
                 the agent; reply in chat. Review and spin pages are snapshots."
                    .to_owned()
            )
        );
        assert_eq!(
            pages(Kind::Codex, &[("run", passed()), ("artifact", passed())]),
            (
                "yes".to_owned(),
                "Snapshots: what you write on a page does not reach the agent; copy it into the \
                 chat."
                    .to_owned()
            )
        );
        assert_eq!(
            pages(Kind::Other, &[("run", passed())]),
            (
                "not checked".to_owned(),
                "golf has no check for this host's pages. For pages, use a Claude or Codex \
                 session."
                    .to_owned()
            )
        );
        assert_eq!(
            pages(Kind::OpenaiChat, &[("run", passed())]),
            (
                "no".to_owned(),
                "ChatGPT Chat cannot use Sites. Use Codex or ChatGPT Cowork.".to_owned()
            )
        );
        // A live session whose earlier session passed the artifact check: its skills do not
        // publish pages.
        assert_eq!(
            pages(
                Kind::ClaudeCode,
                &[
                    ("run", passed()),
                    ("live", Check::new(Outcome::Candidate, None)),
                    ("artifact", passed())
                ]
            ),
            (
                "not checked".to_owned(),
                "golf checks and uses this only where there is no live page.".to_owned()
            )
        );
    }

    #[test]
    fn the_sandbox_row_says_what_golf_measured() {
        let sandbox = |kind: Kind, live: bool, outside: Option<bool>| {
            let mut checks = vec![("run", passed())];
            if live {
                checks.push(("live", Check::new(Outcome::Candidate, None)));
            }
            let table = summary(kind, &state(&checks), outside, true, false);
            row(&table, "golf runs outside the sandbox").0
        };
        assert_eq!(sandbox(Kind::ClaudeCode, true, Some(true)), "yes");
        assert_eq!(sandbox(Kind::ClaudeCode, true, Some(false)), "no");
        assert_eq!(sandbox(Kind::ClaudeCode, true, None), "not checked");
        assert_eq!(sandbox(Kind::Codex, true, None), "not checked");
        assert_eq!(sandbox(Kind::ClaudeRemote, false, None), "not checked");
        let codex = summary(
            Kind::Codex,
            &state(&[
                ("run", passed()),
                ("live", Check::new(Outcome::Candidate, None)),
            ]),
            None,
            true,
            false,
        );
        assert!(
            row(&codex, "golf runs outside the sandbox")
                .1
                .starts_with("golf cannot tell whether Codex sandboxes its commands")
        );
    }
}
