/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Local state for the project host, its lock and its event log.

use std::collections::BTreeMap;
use std::fs;
use std::fs::File;
use std::fs::OpenOptions;
use std::io::Write;
use std::path::Path;
use std::path::PathBuf;
use std::time::SystemTime;

use serde::Deserialize;
use serde::Serialize;
use serde_json::Value;

const PROJECT_FILE: &str = ".golf/session.json";
pub const SITE_MANIFEST: &str = "golf-site.json";
const OUT: &str = ".golf/live";

/// State shared by project host processes.
#[derive(Default, Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ProjectFile {
    /// Increased by every change to this file, so a process can tell another changed it.
    #[serde(default)]
    pub changes: u64,
    /// Settings for this project, by name, such as `timeout-script`.
    #[serde(default)]
    pub settings: BTreeMap<String, Value>,
    #[serde(skip)]
    pub chatgpt_site: Option<ChatgptSite>,
    /// Keys this version of golf does not know, kept so a newer golf's are not lost.
    #[serde(flatten)]
    pub other: serde_json::Map<String, Value>,
}

/// The release channel and, for each harness `golf setup` has run in, the skills it installed.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct SetupRecord {
    /// `full` (PyPI), `beta` or `branch-<name>` (GitHub); reinstalls stay on it.
    pub channel: String,
    #[serde(default)]
    pub harnesses: BTreeMap<String, InstalledSkills>,
    #[serde(flatten)]
    pub other: serde_json::Map<String, Value>,
}

/// The private ChatGPT Site Codex publishes this project's pages to.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ChatgptSite {
    pub project_id: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    #[serde(flatten)]
    pub other: serde_json::Map<String, Value>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ArtifactPage {
    pub url: String,
    pub audience: Audience,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Audience {
    Private,
    Org,
    Users,
    Public,
}

impl Audience {
    pub fn shared_live(&self) -> Option<&'static str> {
        match self {
            Self::Private => None,
            Self::Org => Some("org"),
            Self::Users => Some("users"),
            Self::Public => Some("public"),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct InstalledSkills {
    /// The golf version that installed them.
    pub golf: String,
    pub profile: String,
    #[serde(flatten)]
    pub other: serde_json::Map<String, Value>,
}

#[derive(Clone, Debug)]
pub struct Project {
    pub root: PathBuf,
}

/// The exclusive lock on `.golf/live/.lock`, released when dropped.
pub struct Lock(File);

impl Drop for Lock {
    fn drop(&mut self) {
        // The lock goes with the file handle anyway.
        let _ = self.0.unlock();
    }
}

pub fn now() -> u64 {
    SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

impl Project {
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }

    pub fn out(&self) -> PathBuf {
        self.root.join(OUT)
    }

    pub fn file(&self) -> PathBuf {
        self.root.join(PROJECT_FILE)
    }

    /// Takes the project's lock, waiting while another process holds it.
    pub fn lock(&self) -> std::io::Result<Lock> {
        fs::create_dir_all(self.out())?;
        let file = OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(self.out().join(".lock"))?;
        file.lock()?;
        Ok(Lock(file))
    }

    pub fn read(&self) -> std::io::Result<ProjectFile> {
        let mut file: ProjectFile = match fs::read_to_string(self.file()) {
            Ok(text) => serde_json::from_str(&text)
                .map_err(|e| std::io::Error::other(format!("{PROJECT_FILE}: {e}"))),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(ProjectFile::default()),
            Err(e) => Err(e),
        }?;
        if let Some(settings) = crate::model_artifacts::settings(&self.root)? {
            file.settings = settings;
        }
        file.chatgpt_site = match fs::read(self.root.join(SITE_MANIFEST)) {
            Ok(bytes) => serde_json::from_slice(&bytes)?,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
            Err(error) => return Err(error),
        };
        Ok(file)
    }

    pub(crate) fn write_site(
        &self,
        _lock: &Lock,
        site: Option<&ChatgptSite>,
    ) -> std::io::Result<()> {
        let mut file = tempfile::NamedTempFile::new_in(&self.root)?;
        serde_json::to_writer_pretty(&mut file, &site)?;
        file.write_all(b"\n")?;
        file.persist(self.root.join(SITE_MANIFEST))?;
        Ok(())
    }

    /// Changes the project file under the lock: reads it, applies `change`, counts the change and
    /// writes it to a temporary file renamed over the old one.
    #[cfg(test)]
    pub fn update<R>(&self, change: impl FnOnce(&mut ProjectFile) -> R) -> std::io::Result<R> {
        let lock = self.lock()?;
        let mut file = self.read()?;
        let out = change(&mut file);
        self.write_locked(&lock, &mut file)?;
        Ok(out)
    }

    #[cfg(test)]
    fn write_locked(&self, _lock: &Lock, file: &mut ProjectFile) -> std::io::Result<()> {
        file.changes += 1;
        let temporary = self.out().join("session.json.tmp");
        let text = serde_json::to_string_pretty(&file).map_err(std::io::Error::other)?;
        fs::write(&temporary, text + "\n")?;
        let destination = self.file();
        if let Some(parent) = destination.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::rename(&temporary, destination)
    }

    /// Appends a line to `.golf/live/log.jsonl`.
    pub fn log(&self, entry: &Value) {
        let write = || -> std::io::Result<()> {
            fs::create_dir_all(self.out())?;
            let mut file = OpenOptions::new()
                .create(true)
                .append(true)
                .open(self.out().join("log.jsonl"))?;
            writeln!(file, "{entry}")
        };
        // The log is a record for people; a command does not fail because it cannot be written.
        let _ = write();
    }

    pub fn relative(&self, path: &Path) -> String {
        path.strip_prefix(&self.root)
            .unwrap_or(path)
            .components()
            .fold(String::new(), |mut relative, component| {
                if matches!(component, std::path::Component::RootDir) {
                    relative.push('/');
                } else {
                    if !relative.is_empty() && !relative.ends_with('/') {
                        relative.push('/');
                    }
                    relative.push_str(&component.as_os_str().to_string_lossy());
                }
                relative
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch() -> PathBuf {
        let base = std::env::var_os("TMPDIR").map_or_else(std::env::temp_dir, PathBuf::from);
        let dir = base.join(format!(
            "golf-live-project-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("a scratch folder");
        dir
    }

    #[test]
    fn recorded_folder_paths_use_forward_slashes() {
        let dir = scratch();
        let project = Project::new(&dir);
        assert_eq!(
            project.relative(&project.out().join("v0001_review")),
            ".golf/live/v0001_review"
        );
        fs::remove_dir_all(dir).expect("the scratch folder is removed");
    }

    #[cfg(unix)]
    #[test]
    fn relative_keeps_backslashes_in_unix_file_names() {
        let dir = scratch();
        let project = Project::new(&dir);
        let file = project.root.join(r"a\b.py");
        fs::write(&file, "").expect("a file with a backslash in its name");
        assert_eq!(project.relative(&file), r"a\b.py");
        fs::remove_dir_all(dir).expect("the scratch folder is removed");
    }

    #[test]
    fn keys_golf_does_not_know_are_kept() {
        let dir = scratch();
        let project = Project::new(&dir);
        fs::create_dir_all(dir.join(".golf")).expect("local state directory");
        fs::write(
            project.file(),
            r#"{"next": 1, "newer": {"a": 1}, "setup": {"channel": "full", "later": true,
                "harnesses": {"codex": {"golf": "0.1.0", "profile": "codex-live", "more": 2}}}}"#,
        )
        .expect("a project file from a newer golf");
        project.update(|_| ()).expect("an update");
        let kept: Value =
            serde_json::from_str(&fs::read_to_string(project.file()).expect("the project file"))
                .expect("JSON");
        assert_eq!(kept["newer"], serde_json::json!({"a": 1}));
        assert_eq!(kept["setup"]["later"], true);
        assert_eq!(kept["setup"]["harnesses"]["codex"]["more"], 2);
        fs::remove_dir_all(dir).expect("the scratch folder is removed");
    }
}
