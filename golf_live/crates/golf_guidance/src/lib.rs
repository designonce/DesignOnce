/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! The plugin's guidance for agents, golf's page assets, and the `AGENTS.md` section.

use std::collections::BTreeSet;
use std::fmt;
use std::fs;
use std::io;
use std::path::Path;
use std::str::FromStr;

/// What the entry skill, the README and setup's table say of ChatGPT Chat.
pub const CHATGPT_CHAT_NOTE: &str = "ChatGPT Chat is not supported; use Codex or ChatGPT Cowork.";

/// What a session can show the user.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Profile {
    /// Claude Code on the user's computer: the local page, and a click wakes the agent.
    ClaudeLive,
    /// Codex on the user's computer: the local page, and a click wakes the agent.
    CodexLive,
    /// A Claude host with a live artifact page and snapshot review pages.
    ClaudeArtifact,
    /// A Codex or OpenAI host without the local page: a published snapshot.
    CodexArtifact,
}

impl Profile {
    pub const ALL: [Self; 4] = [
        Self::ClaudeLive,
        Self::CodexLive,
        Self::ClaudeArtifact,
        Self::CodexArtifact,
    ];

    pub fn name(self) -> &'static str {
        self.flags()[0]
    }

    /// The sessions its set is for, as its skills' descriptions and `AGENTS.md` say it.
    pub fn environment(self) -> &'static str {
        match self {
            Self::ClaudeLive => "Claude Code with the golf live page on this computer",
            Self::CodexLive => "Codex with the golf live page on this computer",
            Self::ClaudeArtifact => "Claude with pages published as Claude artifacts",
            Self::CodexArtifact => "Codex with pages published as ChatGPT Sites",
        }
    }

    /// The flags its blocks keep: its name, then its harness and what it shows.
    fn flags(self) -> &'static [&'static str] {
        match self {
            Self::ClaudeLive => &["claude-live", "claude", "live"],
            Self::CodexLive => &["codex-live", "codex", "live"],
            Self::ClaudeArtifact => &["claude-artifact", "claude", "artifact"],
            Self::CodexArtifact => &["codex-artifact", "codex", "artifact"],
        }
    }
}

impl fmt::Display for Profile {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

#[derive(Debug, thiserror::Error)]
#[error(
    "there is no profile {0:?}; the profiles are claude-live, codex-live, claude-artifact and codex-artifact"
)]
pub struct UnknownProfile(String);

impl FromStr for Profile {
    type Err = UnknownProfile;

    fn from_str(name: &str) -> Result<Self, Self::Err> {
        Self::ALL
            .into_iter()
            .find(|profile| profile.name() == name)
            .ok_or_else(|| UnknownProfile(name.to_owned()))
    }
}

/// A page asset that golf writes into a project, optionally for one profile.
pub struct Template {
    pub path: &'static str,
    pub text: &'static str,
    only: &'static [&'static str],
}

impl Template {
    pub fn is_in(&self, profile: Profile) -> bool {
        self.only.is_empty() || self.only.iter().any(|flag| profile.flags().contains(flag))
    }
}

pub struct Skill {
    pub name: &'static str,
    pub files: &'static [Template],
}

pub struct Section {
    pub name: &'static str,
    pub about: &'static str,
    pub text: &'static str,
}

macro_rules! templates {
    ($skill:literal: $($path:literal $(if $($flag:literal)|+)?),+ $(,)?) => {
        &[$(Template {
            path: $path,
            text: include_str!(concat!("../templates/skills/", $skill, "/", $path)),
            only: &[$($($flag),+)?],
        }),+]
    };
}

/// Page assets and starters bundled with golf, by their former skill folder.
pub const SKILLS: [Skill; 1] = [Skill {
    name: "golf-examples",
    files: templates!(
        "golf-examples":
        "style.css",
        "components/viewer.js",
        "components/revisions.js",
        "components/assembly-comparison.js",
        "components/findings.js",
        "components/system-playback.js",
        "components/selection.js",
        "components/components.css",
        "components/example.html",
        "components/example.js",
        "prepare.py",
        "bundle.py",
        "runtime-files.txt",
        "site.py" if "codex-artifact",
        "verify_feed.py" if "codex-artifact",
        "shared/page.js",
        "shared/layout.css",
        "review/review.py",
        "review/index.html",
        "review/review.js",
        "spin/spin.py",
        "spin/index.html",
        "spin/spin.js",
    ),
}];

/// A file in the design-once plugin, named relative to its `skills/` folder.
pub struct PluginFile {
    pub path: &'static str,
    pub text: &'static str,
}

/// All plugin markdown, embedded from the same files that agents read in the plugin.
pub const PLUGIN_FILES: &[PluginFile] = &[
    PluginFile {
        path: "design-once/SKILL.md",
        text: include_str!("../../../plugins/design-once/skills/design-once/SKILL.md"),
    },
    PluginFile {
        path: "design-once/reference/install-failures.md",
        text: include_str!(
            "../../../plugins/design-once/skills/design-once/reference/install-failures.md"
        ),
    },
    PluginFile {
        path: "golf/SKILL.md",
        text: include_str!("../../../plugins/design-once/skills/golf/SKILL.md"),
    },
    PluginFile {
        path: "golf-cad/SKILL.md",
        text: include_str!("../../../plugins/design-once/skills/golf-cad/SKILL.md"),
    },
    PluginFile {
        path: "golf-cad/reference/api.md",
        text: include_str!("../../../plugins/design-once/skills/golf-cad/reference/api.md"),
    },
    PluginFile {
        path: "golf-cad/reference/errors.md",
        text: include_str!("../../../plugins/design-once/skills/golf-cad/reference/errors.md"),
    },
    PluginFile {
        path: "golf-cad/reference/ids.md",
        text: include_str!("../../../plugins/design-once/skills/golf-cad/reference/ids.md"),
    },
    PluginFile {
        path: "golf-cad/reference/live-commands.md",
        text: include_str!(
            "../../../plugins/design-once/skills/golf-cad/reference/live-commands.md"
        ),
    },
    PluginFile {
        path: "golf-cad/reference/saved-models.md",
        text: include_str!(
            "../../../plugins/design-once/skills/golf-cad/reference/saved-models.md"
        ),
    },
    PluginFile {
        path: "golf-cad/reference/workflow.md",
        text: include_str!("../../../plugins/design-once/skills/golf-cad/reference/workflow.md"),
    },
    PluginFile {
        path: "golf-cad/sessions/claude-artifact.md",
        text: include_str!(
            "../../../plugins/design-once/skills/golf-cad/sessions/claude-artifact.md"
        ),
    },
    PluginFile {
        path: "golf-cad/sessions/claude-live.md",
        text: include_str!("../../../plugins/design-once/skills/golf-cad/sessions/claude-live.md"),
    },
    PluginFile {
        path: "golf-cad/sessions/codex-artifact.md",
        text: include_str!(
            "../../../plugins/design-once/skills/golf-cad/sessions/codex-artifact.md"
        ),
    },
    PluginFile {
        path: "golf-cad/sessions/codex-live.md",
        text: include_str!("../../../plugins/design-once/skills/golf-cad/sessions/codex-live.md"),
    },
    PluginFile {
        path: "golf-review/SKILL.md",
        text: include_str!("../../../plugins/design-once/skills/golf-review/SKILL.md"),
    },
    PluginFile {
        path: "golf-review/reference/compare.md",
        text: include_str!("../../../plugins/design-once/skills/golf-review/reference/compare.md"),
    },
    PluginFile {
        path: "golf-review/reference/engineering.md",
        text: include_str!(
            "../../../plugins/design-once/skills/golf-review/reference/engineering.md"
        ),
    },
    PluginFile {
        path: "golf-pages/SKILL.md",
        text: include_str!("../../../plugins/design-once/skills/golf-pages/SKILL.md"),
    },
    PluginFile {
        path: "golf-pages/reference/cinema-api.md",
        text: include_str!(
            "../../../plugins/design-once/skills/golf-pages/reference/cinema-api.md"
        ),
    },
    PluginFile {
        path: "golf-pages/reference/components.md",
        text: include_str!(
            "../../../plugins/design-once/skills/golf-pages/reference/components.md"
        ),
    },
    PluginFile {
        path: "golf-pages/reference/feed-and-components.md",
        text: include_str!(
            "../../../plugins/design-once/skills/golf-pages/reference/feed-and-components.md"
        ),
    },
    PluginFile {
        path: "golf-pages/reference/offline-review-spin.md",
        text: include_str!(
            "../../../plugins/design-once/skills/golf-pages/reference/offline-review-spin.md"
        ),
    },
    PluginFile {
        path: "golf-pages/reference/style-guide.md",
        text: include_str!(
            "../../../plugins/design-once/skills/golf-pages/reference/style-guide.md"
        ),
    },
    PluginFile {
        path: "golf-pages/sessions/claude-artifact.md",
        text: include_str!(
            "../../../plugins/design-once/skills/golf-pages/sessions/claude-artifact.md"
        ),
    },
    PluginFile {
        path: "golf-pages/sessions/claude-live.md",
        text: include_str!(
            "../../../plugins/design-once/skills/golf-pages/sessions/claude-live.md"
        ),
    },
    PluginFile {
        path: "golf-pages/sessions/codex-artifact.md",
        text: include_str!(
            "../../../plugins/design-once/skills/golf-pages/sessions/codex-artifact.md"
        ),
    },
    PluginFile {
        path: "golf-pages/sessions/codex-live.md",
        text: include_str!("../../../plugins/design-once/skills/golf-pages/sessions/codex-live.md"),
    },
];

/// Existing topic names remain aliases for the plugin's reference files.
pub const SECTIONS: [Section; 7] = [
    Section {
        name: "workflow",
        about: "Build, inspect and analyse saved models, and show features in section views",
        text: include_str!("../../../plugins/design-once/skills/golf-cad/reference/workflow.md"),
    },
    Section {
        name: "live",
        about: "The live page, its commands and message JSON fields",
        text: include_str!(
            "../../../plugins/design-once/skills/golf-cad/reference/live-commands.md"
        ),
    },
    Section {
        name: "api",
        about: "golf's classes and functions in a script, with examples",
        text: include_str!("../../../plugins/design-once/skills/golf-cad/reference/api.md"),
    },
    Section {
        name: "compare",
        about: "Choose evidence for revision changes, assembly matches, interference and features",
        text: include_str!("../../../plugins/design-once/skills/golf-review/reference/compare.md"),
    },
    Section {
        name: "ids",
        about: "Stable IDs, handles and selections for repeated parts",
        text: include_str!("../../../plugins/design-once/skills/golf-cad/reference/ids.md"),
    },
    Section {
        name: "errors",
        about: "What each error kind means and what to do",
        text: include_str!("../../../plugins/design-once/skills/golf-cad/reference/errors.md"),
    },
    Section {
        name: "saved-models",
        about: "Read named models, preserve alternative builds and check report inputs",
        text: include_str!(
            "../../../plugins/design-once/skills/golf-cad/reference/saved-models.md"
        ),
    },
];

/// The files the live page serves beside its own, one path per line.
pub const RUNTIME_FILES: &str = include_str!("../templates/skills/golf-examples/runtime-files.txt");

const AGENTS: &str = include_str!("../templates/AGENTS.md");

/// The text between golf's markers in a project's `AGENTS.md`.
pub fn agents_section() -> &'static str {
    AGENTS
}

/// Every file under `folder`, by its path from `folder` with `/` between parts; none if `folder`
/// does not exist.
pub fn files_in(folder: &Path) -> io::Result<BTreeSet<String>> {
    let mut found = BTreeSet::new();
    let mut folders = vec![folder.to_owned()];
    while let Some(next) = folders.pop() {
        let entries = match fs::read_dir(&next) {
            Err(e) if e.kind() == io::ErrorKind::NotFound && next == folder => break,
            entries => entries?,
        };
        for entry in entries {
            let path = entry?.path();
            if path.is_dir() {
                folders.push(path);
            } else if let Ok(relative) = path.strip_prefix(folder) {
                found.insert(relative.to_string_lossy().replace('\\', "/"));
            }
        }
    }
    Ok(found)
}

/// How the files under `folder` differ from a list of wanted paths and texts.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Differences {
    pub extra: Vec<String>,
    pub differ: Vec<String>,
}

pub fn differences(folder: &Path, wanted: &[(String, String)]) -> io::Result<Differences> {
    let present = files_in(folder)?;
    let extra = present
        .iter()
        .filter(|path| wanted.iter().all(|(p, _)| p != *path))
        .cloned()
        .collect();
    let differ = wanted
        .iter()
        .filter(|(path, text)| fs::read_to_string(folder.join(path)).ok().as_ref() != Some(text))
        .map(|(path, _)| path.clone())
        .collect();
    Ok(Differences { extra, differ })
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;
    use std::path::Path;
    use std::path::PathBuf;

    use super::*;

    #[test]
    fn plugin_table_contains_every_markdown_file() {
        let folder = std::env::var_os("GOLF_PLUGIN_SKILLS")
            .map(PathBuf::from)
            .unwrap_or_else(|| {
                Path::new(option_env!("CARGO_MANIFEST_DIR").unwrap_or("."))
                    .join("../../plugins/design-once/skills")
            });
        let actual = files_in(&folder)
            .expect("plugin skills are readable")
            .into_iter()
            .filter(|path| path.ends_with(".md"))
            .collect::<BTreeSet<_>>();
        let listed = PLUGIN_FILES
            .iter()
            .map(|file| file.path.to_owned())
            .collect();
        assert_eq!(actual, listed);
    }

    /// The front matter's `name` and `description`, and the number of lines after it.
    fn front_matter(text: &str) -> (&str, &str, usize) {
        let rest = text
            .strip_prefix("---\n")
            .expect("front matter at the start");
        let (head, body) = rest.split_once("\n---\n").expect("front matter closed");
        let field = |name: &str| {
            head.lines()
                .find_map(|l| l.strip_prefix(name))
                .expect("a front matter field")
        };
        (
            field("name: "),
            field("description: "),
            body.lines().count(),
        )
    }

    #[test]
    fn plugin_cad_artifact_guide_is_embedded() {
        let guide = PLUGIN_FILES
            .iter()
            .find(|file| file.path == "golf-cad/sessions/claude-artifact.md")
            .expect("Claude artifact guide is embedded");
        assert!(guide.text.contains("Claude"));
        assert!(guide.text.ends_with('\n'));
    }

    #[test]
    fn plugin_skills_have_front_matter_within_the_limits() {
        for file in PLUGIN_FILES
            .iter()
            .filter(|file| file.path.ends_with("/SKILL.md"))
        {
            let (name, description, body) = front_matter(file.text);
            assert_eq!(file.path, format!("{name}/SKILL.md"));
            assert!(
                (1..=1024).contains(&description.len()),
                "{name}'s description"
            );
            assert!(body <= 500, "{name} has {body} lines");
        }
    }

    #[test]
    fn only_page_assets_remain_in_the_template_manifest() {
        assert_eq!(SKILLS.len(), 1);
        let assets = SKILLS[0].files;
        assert_eq!(SKILLS[0].name, "golf-examples");
        assert!(assets.iter().all(|file| !file.path.ends_with(".md")));
        assert!(assets.iter().any(|file| file.path == "prepare.py"));
        assert!(assets.iter().any(|file| file.path == "review/review.py"));
        assert!(assets.iter().any(|file| file.path == "spin/spin.py"));
        for profile in Profile::ALL {
            let selected = assets
                .iter()
                .filter(|file| file.is_in(profile))
                .map(|file| file.path)
                .collect::<BTreeSet<_>>();
            assert_eq!(
                selected.contains("site.py"),
                profile == Profile::CodexArtifact
            );
            assert_eq!(
                selected.contains("verify_feed.py"),
                profile == Profile::CodexArtifact
            );
        }
    }

    #[test]
    fn manifest_and_profile_flags_are_known_flags() {
        let flags = Profile::ALL
            .iter()
            .flat_map(|profile| profile.flags().iter().copied())
            .collect::<BTreeSet<_>>();
        assert_eq!(
            flags,
            [
                "claude-live",
                "claude",
                "live",
                "codex-live",
                "codex",
                "claude-artifact",
                "artifact",
                "codex-artifact"
            ]
            .into_iter()
            .collect()
        );
        for skill in &SKILLS {
            for file in skill.files {
                assert!(
                    file.only.iter().all(|flag| flags.contains(flag)),
                    "{}/{}",
                    skill.name,
                    file.path
                );
            }
        }
    }

    #[test]
    fn differences_name_extra_missing_and_changed_files() {
        let base = std::env::var_os("TMPDIR").map_or_else(std::env::temp_dir, PathBuf::from);
        let folder = base.join(format!("golf-guidance-differences-{}", std::process::id()));
        let _ = fs::remove_dir_all(&folder);
        let wanted = [
            ("same.md".to_owned(), "same\n".to_owned()),
            ("a/changed.md".to_owned(), "new\n".to_owned()),
            ("missing.md".to_owned(), "missing\n".to_owned()),
        ];
        assert_eq!(
            differences(&folder, &wanted).expect("a missing folder compares"),
            Differences {
                extra: Vec::new(),
                differ: wanted.iter().map(|(p, _)| p.clone()).collect(),
            }
        );
        fs::create_dir_all(folder.join("a")).expect("a scratch folder");
        fs::write(folder.join("same.md"), "same\n").expect("a file");
        fs::write(folder.join("a/changed.md"), "old\n").expect("a file");
        fs::write(folder.join("a/extra.md"), "extra\n").expect("a file");
        assert_eq!(
            differences(&folder, &wanted).expect("the folder compares"),
            Differences {
                extra: vec!["a/extra.md".to_owned()],
                differ: vec!["a/changed.md".to_owned(), "missing.md".to_owned()],
            }
        );
        fs::remove_dir_all(folder).expect("the scratch folder is removed");
    }

    #[test]
    fn profiles_are_named_and_parsed_alike() {
        for profile in Profile::ALL {
            assert_eq!(profile.name().parse::<Profile>().ok(), Some(profile));
        }
        assert!("claude".parse::<Profile>().is_err());
        assert!("files".parse::<Profile>().is_err());
    }
}
