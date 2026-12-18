/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! `golf site`: the project's private ChatGPT Site, which Codex publishes golf's live viewer,
//! pages and setup's check page to, kept in `golf-site.json`.

mod template;

use std::collections::BTreeMap;
use std::fs;
use std::io;
use std::io::Read;
use std::path::Path;
use std::path::PathBuf;
use std::process::ExitCode;

use base64::Engine;
use serde_json::Value;
use serde_json::json;
use sha2::Digest;

use crate::live;
use crate::project::ChatgptSite;
use crate::project::Project;
use crate::project::SITE_MANIFEST;

/// Where the agent keeps a local mirror of the Site's pages, from the project folder.
const PAGES: &str = "pages";

/// The end of the name golf gives a project's Site, the start it gives in its place where the
/// project's own name starts with a digit, and the most characters of the project's own name.
/// Sites takes a name that starts with a lower-case letter and goes on with lower-case letters,
/// digits and single hyphens.
const NAME_END: &str = "-golf";
const NAME_START: &str = "golf-";
const NAME_LENGTH: usize = 40;

/// Generic container or workspace folder names that do not name a real CAD project.
const GENERIC_FOLDERS: &[&str] = &[
    "app",
    "chat",
    "code",
    "codex",
    "container",
    "cowork",
    "data",
    "default",
    "dir",
    "files",
    "folder",
    "home",
    "mnt",
    "project",
    "repo",
    "root",
    "sandbox",
    "session",
    "src",
    "temp",
    "tmp",
    "untitled",
    "work",
    "workspace",
];

/// Prefixes commonly attached to machine-generated workspace IDs, such as `work-75e38d289984`.
const OPAQUE_PREFIXES: &[&str] = &[
    "chat",
    "codex",
    "cowork",
    "job",
    "project",
    "run",
    "sandbox",
    "session",
    "task",
    "temp",
    "thread",
    "tmp",
    "work",
    "workspace",
    "ws",
];

/// A suggested Site slug and whether it came from a meaningful project name rather than a generic
/// or machine-generated workspace folder name.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct SuggestedName {
    pub slug: String,
    pub specific: bool,
    pub folder: String,
}

fn is_hex_id(joined: &str) -> bool {
    joined.len() >= 8
        && joined.bytes().all(|b| b.is_ascii_hexdigit())
        && (joined.len() >= 12 || joined.bytes().any(|b| b.is_ascii_digit()))
}

/// Whether `raw` is a generic workspace folder name or an opaque machine-generated ID such as
/// `75e38d289984` or a UUID.
fn is_opaque_folder_name(raw: &str) -> bool {
    let lower = raw.trim().to_lowercase();
    let tokens = lower
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|word| !word.is_empty())
        .collect::<Vec<_>>();
    if tokens.is_empty() {
        return true;
    }
    if tokens.len() == 1 && GENERIC_FOLDERS.contains(&tokens[0]) {
        return true;
    }
    if tokens.iter().all(|t| t.bytes().all(|b| b.is_ascii_digit())) {
        return true;
    }
    let joined = tokens.concat();
    if is_hex_id(&joined) {
        return true;
    }
    if tokens.len() >= 2 && OPAQUE_PREFIXES.contains(&tokens[0]) {
        let rest = tokens[1..].concat();
        if rest.bytes().all(|b| b.is_ascii_digit())
            || (rest.len() >= 6 && rest.bytes().all(|b| b.is_ascii_hexdigit()))
        {
            return true;
        }
    }
    false
}

/// Normalizes `raw` to a valid ChatGPT Sites slug ending with `-golf` (or starting with `golf-`
/// when `raw` starts with a digit). Returns `None` if `raw` has no ASCII letters or digits.
pub(crate) fn normalize_slug(raw: &str) -> Option<String> {
    let words = raw.to_lowercase();
    let slug = words
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|word| !word.is_empty())
        .collect::<Vec<_>>()
        .join("-");
    let slug = slug[..slug.len().min(NAME_LENGTH)].trim_end_matches('-');
    let first = slug.bytes().next()?;
    if slug.ends_with(NAME_END) || slug.starts_with(NAME_START) {
        Some(slug.to_owned())
    } else if first.is_ascii_digit() {
        Some(format!("{NAME_START}{slug}"))
    } else {
        Some(format!("{slug}{NAME_END}"))
    }
}

/// Suggests a Site name from the recorded project name or the project folder's name, noting
/// whether the folder name actually identifies the project.
pub(crate) fn suggest(project: &Project) -> SuggestedName {
    let named = project
        .read()
        .ok()
        .and_then(|file| file.other.get("name")?.as_str().map(str::to_owned));
    let folder = project
        .root
        .file_name()
        .map_or_else(String::new, |name| name.to_string_lossy().into_owned());
    if let Some(raw) = named
        && let Some(slug) = normalize_slug(&raw)
    {
        return SuggestedName {
            slug,
            specific: true,
            folder,
        };
    }
    if is_opaque_folder_name(&folder) {
        return SuggestedName {
            slug: format!("project{NAME_END}"),
            specific: false,
            folder,
        };
    }
    match normalize_slug(&folder) {
        Some(slug) => SuggestedName {
            slug,
            specific: true,
            folder,
        },
        None => SuggestedName {
            slug: format!("project{NAME_END}"),
            specific: false,
            folder,
        },
    }
}

/// What the agent asks the user before it creates the project's Site: no tool can delete a Site,
/// so one is never made without the user's yes, and the user can always pick a different name.
pub(crate) fn question(suggested: &SuggestedName) -> String {
    if suggested.specific {
        format!(
            "To publish golf's live viewer and pages for this project, I need to create one \
             private ChatGPT Site named {} in your account (or another name you prefer). Only you \
             can open it. I cannot delete it afterwards; you can, from your Sites. Every page of \
             this project goes on it. May I create it, or would you like a different name?",
            suggested.slug
        )
    } else {
        "To publish golf's live viewer and pages for this project, I need to create one private \
         ChatGPT Site in your account. Only you can open it. I cannot delete it afterwards; you \
         can, from your Sites. Every page of this project goes on it. May I create it, and what \
         name would you like for it?"
            .to_owned()
    }
}

/// Guidance for the agent on choosing and confirming the Site's name when asking the user.
pub(crate) fn name_guidance(suggested: &SuggestedName) -> String {
    let naming = if suggested.specific {
        format!(
            "Propose the slug {} from ask_user, and let the user approve it or suggest another \
             name. Use whichever valid lowercase slug (letters, digits and single internal \
             hyphens, starting with a letter) the user chooses.",
            suggested.slug
        )
    } else {
        format!(
            "The workspace folder name ({:?}) is generic or machine-generated; do NOT use it as \
             the Site name. When asking ask_user, suggest a short, descriptive lowercase slug \
             ending in -golf based on what the user is designing or any STEP/CAD files in the \
             project (for example, gearbox-housing-golf), and invite the user to approve that \
             name or suggest another. If the design topic is not known yet, ask the user what to \
             name the Site.",
            suggested.folder
        )
    };
    format!(
        "{naming} Before asking for approval, check the proposed slug with list_sites (role: \"owner\") \
        when available. If it matches an owned Site, ask once whether to reuse that Site for this project \
        or choose another name. On approval to reuse it, confirm its identity and private access with \
        get_site, record its project_id, and follow the existing Site steps. A visible listing cannot guarantee availability."
    )
}

pub(crate) fn recorded(root: &Path) -> Option<ChatgptSite> {
    Project::new(root).read().ok()?.chatgpt_site
}

/// Subcommands on `golf site`.
#[derive(Debug, clap::Subcommand)]
pub(crate) enum SiteCommand {
    /// Installs golf's live root viewer and Vinext Worker API (D1 + R2) into a Site checkout,
    /// preserving existing sub-pages, `pages.json`, starter configuration and `.git`.
    Init {
        /// Path to the Site source checkout folder: `.` where the golf project is in the checkout,
        /// or another folder.
        checkout: PathBuf,
        /// Copy `.golf/live/setup-check/` into `setup-check/` beside the live viewer.
        #[arg(long)]
        with_setup_check: bool,
        /// Copy `.golf/live/setup-diagnose/` into `setup-diagnose/` beside the live viewer.
        #[arg(long)]
        with_setup_diagnose: bool,
        /// Also export a static snapshot (`state.json` + transfer models) for fallback viewing.
        #[arg(long)]
        snapshot: bool,
    },
    /// Refreshes a setup page on an existing Site.
    SetupPage {
        checkout: PathBuf,
        #[arg(value_parser = ["setup-check", "setup-diagnose"])]
        folder: String,
    },
    /// Exports a static snapshot (`state.json`, recorded transfer models and analysis extras) into
    /// a Site checkout so the root live viewer works even when live Worker push is unavailable.
    Snapshot {
        /// Path to the Site source checkout folder (or its `public/`/`dist/` folder).
        checkout: PathBuf,
    },
}

/// What `golf site` takes.
#[derive(Debug, clap::Args)]
pub(crate) struct Args {
    #[command(subcommand)]
    command: Option<SiteCommand>,
    /// The project_id create_site gave, to record as the project's Site.
    #[arg(long, requires = "name")]
    record: Option<String>,
    /// The Site's name, its slug.
    #[arg(long, requires = "record")]
    name: Option<String>,
    /// The Site's deployed HTTPS URL, as save_version_and_deploy_private or get_site gave it.
    #[arg(long, requires = "record")]
    url: Option<String>,
    /// Records the Site in place of another one already recorded. Only when the user asked for a
    /// new Site.
    #[arg(long, requires = "record")]
    replace: bool,
    /// Forgets the recorded Site. Only when get_site says it is not found or deleted.
    #[arg(long, conflicts_with = "record")]
    forget: bool,
}

impl Args {
    pub(crate) fn is_read_only(&self) -> bool {
        self.command.is_none() && self.record.is_none() && !self.forget
    }
}

#[derive(Debug, thiserror::Error)]
pub(crate) enum SiteError {
    #[error(
        "{SITE_MANIFEST} already records this project's ChatGPT Site, {} ({}). Publish to it. \
         Pass --replace only when the user asked for a new Site; otherwise tell the user that \
         the Site you just created is not used and that they can delete it from their Sites.",
        .0.name,
        .0.project_id
    )]
    Another(ChatgptSite),
    #[error("{0:?} is not a project_id or a Site's name: no spaces, and not empty")]
    NotAName(String),
    #[error("{0:?} is not a valid Site HTTPS URL")]
    InvalidUrl(String),
    #[error("{0}")]
    Scaffold(String),
    #[error(transparent)]
    Io(#[from] io::Error),
}

pub(crate) fn site_origin(raw: &str, loopback_http: bool) -> io::Result<String> {
    let bad_origin = || {
        io::Error::new(
            io::ErrorKind::InvalidInput,
            "Site URL must be an HTTPS origin without credentials, a path, a query or a fragment",
        )
    };
    let raw = raw.trim();
    if raw.contains(char::is_whitespace) || raw.contains(['\\', '"']) {
        return Err(bad_origin());
    }
    let url = url::Url::parse(raw).map_err(|_| bad_origin())?;
    let local = match url.host() {
        Some(url::Host::Ipv4(ip)) => ip.is_loopback(),
        Some(url::Host::Ipv6(ip)) => ip.is_loopback(),
        Some(url::Host::Domain(name)) => name == "localhost",
        None => return Err(bad_origin()),
    };
    if !(url.scheme() == "https" || (loopback_http && local && url.scheme() == "http"))
        || !url.username().is_empty()
        || url.password().is_some()
        || url.path() != "/"
        || url.query().is_some()
        || url.fragment().is_some()
    {
        return Err(bad_origin());
    }
    Ok(url.origin().ascii_serialization())
}

/// Records `site` as the project's Site, and returns the one it replaced.
pub(crate) fn record(
    project: &Project,
    mut site: ChatgptSite,
    replace: bool,
) -> Result<Option<ChatgptSite>, SiteError> {
    if let Some(bad) = [&site.project_id, &site.name]
        .into_iter()
        .find(|s| s.is_empty() || s.contains(char::is_whitespace))
    {
        return Err(SiteError::NotAName(bad.clone()));
    }
    if let Some(url) = site.url.take() {
        site.url = Some(site_origin(&url, false).map_err(|_| SiteError::InvalidUrl(url))?);
    }
    let lock = project.lock()?;
    let previous = project.read()?.chatgpt_site;
    match &previous {
        Some(old) if old.project_id != site.project_id && !replace => {
            Err(SiteError::Another(old.clone()))
        }
        old => {
            // Updating the same project_id preserves its URL unless a new one is given.
            if let Some(prev) = old
                && prev.project_id == site.project_id
            {
                if site.url.is_none() {
                    site.url.clone_from(&prev.url);
                }
                if let Some(verifier) = prev.other.get(crate::live::site_push::VERIFIER) {
                    site.other
                        .insert(crate::live::site_push::VERIFIER.into(), verifier.clone());
                }
            }
            project.write_site(&lock, Some(&site))?;
            Ok(previous.filter(|prev| prev.project_id != site.project_id))
        }
    }
}

/// What `golf site` prints where no Site is recorded: the suggested name (if the project has one),
/// naming guidance, and the question to ask the user first.
fn unrecorded(project: &Project) -> Value {
    let suggested = suggest(project);
    json!({
        "chatgpt_site": null,
        "pages": PAGES,
        "name": suggested.specific.then_some(&suggested.slug),
        "name_guidance": name_guidance(&suggested),
        "ask_user": question(&suggested),
    })
}

fn uses_public(checkout: &Path) -> bool {
    checkout.join("public").is_dir()
        || checkout.join("worker").is_dir()
        || checkout.join("vite.config.ts").is_file()
}

fn static_root(checkout: &Path) -> PathBuf {
    if checkout
        .file_name()
        .is_some_and(|n| n == "public" || n == "dist")
    {
        checkout.to_path_buf()
    } else if uses_public(checkout) {
        checkout.join("public")
    } else {
        checkout.join("dist")
    }
}

#[cfg(test)]
#[path = "site/runtime_tests.rs"]
mod runtime_tests;

const INSTALL_RECORD: &str = ".openai/golf-install.json";
const STARTER_HOME: &str = "c2293d77b0cff0d149cc153eae96eb6f807f0967b12a177b387f8d9b695f6d7f";
const STARTER_SCHEMA: &str = "13ddacbf0be50e054d450a6c642b7fdc1aa943fd6b99084711e07e58b600390d";

fn existing(path: &Path) -> io::Result<Option<Vec<u8>>> {
    match fs::read(path) {
        Ok(bytes) => Ok(Some(bytes)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    }
}

fn conflict(path: &Path) -> SiteError {
    SiteError::Scaffold(format!(
        "Existing file {} needs manual integration before golf can install its viewer.",
        path.display()
    ))
}

fn destination(root: &Path, rel: &Path) -> Result<PathBuf, SiteError> {
    let path = root.join(rel);
    if rel
        .ancestors()
        .any(|ancestor| root.join(ancestor).is_symlink())
    {
        return Err(conflict(&path));
    }
    Ok(path)
}

// The legacy page publisher built the index from pages.json. Compare the complete document.
fn legacy_page_list(manifest: &Path, old: &[u8]) -> io::Result<bool> {
    const PLACEHOLDER: &[u8] = b"<!doctype html><title>golf pages</title><p>No pages yet.</p>";
    if old.strip_suffix(b"\n").unwrap_or(old) == PLACEHOLDER {
        return Ok(true);
    }
    let Some(bytes) = existing(manifest)? else {
        return Ok(false);
    };
    #[derive(serde::Deserialize)]
    struct Page {
        id: String,
        title: Option<String>,
        added: Option<String>,
    }
    let Ok(pages) = serde_json::from_slice::<Vec<Page>>(&bytes) else {
        return Ok(false);
    };
    let escape = |text: &str| {
        text.replace('&', "&amp;")
            .replace('<', "&lt;")
            .replace('>', "&gt;")
            .replace('"', "&quot;")
            .replace('\'', "&#x27;")
    };
    let links = pages
        .iter()
        .map(|page| {
            let title = page
                .title
                .as_deref()
                .filter(|t| !t.is_empty())
                .unwrap_or(&page.id);
            let date: String = page
                .added
                .as_deref()
                .unwrap_or("")
                .chars()
                .take("YYYY-MM-DD".len())
                .collect();
            format!(
                "    <li><a href=\"{}/\">{}</a> <small>{}</small></li>",
                escape(&page.id),
                escape(title),
                escape(&date)
            )
        })
        .collect::<Vec<_>>()
        .join("\n");
    Ok(format!(concat!(
        "<!doctype html>\n<html lang=\"en\">\n<head>\n<meta charset=\"utf-8\">\n",
        "<meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">\n<title>golf pages</title>\n",
        "<style>body{{font:16px/1.5 system-ui,sans-serif;max-width:40rem;margin:2rem auto;padding:0 1rem}}",
        "small{{color:#666}}</style>\n</head>\n<body>\n<h1>golf pages</h1>\n<p>Newest first.</p>\n",
        "<ul>\n{}\n</ul>\n</body>\n</html>\n"), links).as_bytes() == old)
}

struct Install<'a> {
    checkout: &'a Path,
    hashes: BTreeMap<PathBuf, String>,
    files: BTreeMap<PathBuf, Vec<u8>>,
    remove_home: Option<PathBuf>,
    obsolete_pages: BTreeMap<PathBuf, String>,
}

impl<'a> Install<'a> {
    fn new(checkout: &'a Path) -> Result<Self, SiteError> {
        let path = destination(checkout, Path::new(INSTALL_RECORD))?;
        let hashes = existing(&path)?
            .map(|bytes| serde_json::from_slice(&bytes))
            .transpose()
            .map_err(io::Error::other)?
            .unwrap_or_default();
        Ok(Self {
            checkout,
            hashes,
            files: BTreeMap::new(),
            remove_home: None,
            obsolete_pages: BTreeMap::new(),
        })
    }

    fn owned(&mut self, rel: &Path, bytes: Vec<u8>) -> Result<(), SiteError> {
        let path = destination(self.checkout, rel)?;
        let hash = live::site_push::sha256_hex(&bytes);
        if let Some(old) = existing(&path)? {
            let previous = live::site_push::sha256_hex(&old);
            let starter = rel == Path::new("db/schema.ts") && previous == STARTER_SCHEMA;
            let check =
                rel.ends_with("setup-check/index.html") && crate::setup::is_generated_check(&old);
            let page_list = path == static_root(self.checkout).join("index.html")
                && legacy_page_list(&path.with_file_name("pages.json"), &old)?;
            let legacy = include_str!("site/legacy.sha256").lines().any(|line| {
                line.split_once(' ')
                    .is_some_and(|(digest, name)| previous == digest && rel.ends_with(name))
            });
            if previous != hash
                && !starter
                && !check
                && !page_list
                && !legacy
                && self.hashes.get(rel) != Some(&previous)
            {
                return Err(conflict(&path));
            }
        }
        self.hashes.insert(rel.to_owned(), hash);
        self.files.insert(rel.to_owned(), bytes);
        Ok(())
    }

    fn setup_page(
        &mut self,
        project: &Project,
        root: &Path,
        folder: &str,
    ) -> Result<PathBuf, SiteError> {
        let source = project.out().join(folder);
        if !source.join("index.html").is_file() {
            return Err(SiteError::Scaffold(format!(
                "Run golf setup to create {folder}."
            )));
        }
        let rel = root.join(folder);
        if folder == "setup-diagnose" {
            let data = rel.join("data.js");
            let transfer = rel.join("model.golf-transfer");
            if !self.hashes.contains_key(&data)
                && let Some(old_data) = existing(&destination(self.checkout, &data)?)?
                && let Some(old_model) = existing(&destination(self.checkout, &transfer)?)?
                && crate::setup::is_generated_diagnose(&old_data, &old_model)
            {
                let base64 = base64::engine::general_purpose::STANDARD.encode(&old_model) + "\n";
                for (path, bytes) in [
                    (data, old_data),
                    (transfer, old_model),
                    (rel.join("model.golf-transfer.b64.txt"), base64.into_bytes()),
                ] {
                    self.hashes
                        .entry(path)
                        .or_insert_with(|| live::site_push::sha256_hex(&bytes));
                }
            }
        }
        for file in fs::read_dir(source)? {
            let file = file?;
            if !file.file_type()?.is_file() {
                return Err(conflict(&file.path()));
            }
            self.owned(&rel.join(file.file_name()), fs::read(file.path())?)?;
        }
        destination(self.checkout, &rel)
    }

    fn viewer(
        &mut self,
        root: &Path,
        runtime: &Path,
        pages: &Path,
    ) -> Result<Vec<String>, SiteError> {
        let selection = crate::runtime::Runtime::installed().map_err(io::Error::other)?;
        self.viewer_with_runtime(root, runtime, pages, &selection)
    }

    fn viewer_with_runtime(
        &mut self,
        root: &Path,
        runtime: &Path,
        pages: &Path,
        selection: &crate::runtime::Runtime,
    ) -> Result<Vec<String>, SiteError> {
        let mut written = Vec::new();
        let authored = pages.join("index.html").is_file();
        let prefix = if authored { "" } else { "viewer/" };
        let mut sources = BTreeMap::new();
        if authored {
            if pages.is_symlink() {
                return Err(conflict(pages));
            }
            crate::page::authored::page_files(pages, pages, &mut sources)?;
            for (name, path) in &sources {
                if matches!(name.as_str(), "state.json" | "golf-host.json")
                    || name.starts_with("golf/")
                {
                    return Err(conflict(path));
                }
                let mut bytes = fs::read(path)?;
                crate::pick_png::strip(&mut bytes)?;
                self.owned(&root.join(name), bytes)?;
                written.push(name.clone());
            }
        }
        for name in live::PAGE_FILES
            .into_iter()
            .chain(live::runtime_file_names())
            .filter(|name| selection.includes(name))
        {
            if sources.contains_key(name) {
                continue;
            }
            let src = runtime.join(name);
            if let Some(bytes) = selection
                .shim(name)
                .map(|shim| Ok(Some(shim.into_bytes())))
                .unwrap_or_else(|| existing(&src))?
            {
                let rel = format!("{prefix}{name}");
                self.owned(&root.join(&rel), bytes)?;
                written.push(rel);
            } else if name == "cinema.js"
                || name == "golf-feed.js"
                || live::PAGE_FILES.contains(&name)
            {
                return Err(SiteError::Scaffold(format!(
                    "Missing viewer asset {}",
                    src.display()
                )));
            }
        }
        for name in [
            "stage.js",
            "components/viewer.js",
            "components/selection.js",
            "components/revisions.js",
            "components/assembly-comparison.js",
        ] {
            let bytes = fs::read(runtime.join(name))?;
            if sources.contains_key(name) {
                continue;
            }
            let rel = format!("{prefix}{name}");
            self.owned(&root.join(&rel), bytes)?;
            written.push(rel);
        }
        if authored {
            self.owned(
                &root.join("golf-host.json"),
                json_bytes(&json!({"golf_host":"site"}))?,
            )?;
        } else {
            let stage = fs::read_to_string(runtime.join("stage.html"))?
                .replacen(
                    "<html lang=\"en\">",
                    "<html lang=\"en\" data-live-mode=\"site\">",
                    1,
                )
                .replace("src=\"./stage.js\"", "src=\"./viewer/stage.js\"");
            self.owned(&root.join("index.html"), stage.into_bytes())?;
            written.push("index.html".to_owned());
        }
        if matches!(selection, crate::runtime::Runtime::Npm { .. }) {
            for prefix in ["", "viewer/"] {
                for name in crate::runtime::NPM_FILES {
                    let rel = root.join(format!("{prefix}{name}"));
                    if self.files.contains_key(&rel) {
                        continue;
                    }
                    if let Some(hash) = self.hashes.get(&rel) {
                        let path = destination(self.checkout, &rel)?;
                        if let Some(bytes) = existing(&path)?
                            && live::site_push::sha256_hex(&bytes) != *hash
                        {
                            return Err(conflict(&path));
                        }
                        self.obsolete_pages.insert(rel.clone(), hash.clone());
                        self.hashes.remove(&rel);
                    }
                }
            }
        }
        let inventory = Path::new(".openai/golf-authored.json");
        let old: Vec<PathBuf> = existing(&destination(self.checkout, inventory)?)?
            .map(|bytes| serde_json::from_slice(&bytes))
            .transpose()
            .map_err(io::Error::other)?
            .unwrap_or_default();
        for path in old {
            if path.starts_with(root)
                && !self.files.contains_key(&path)
                && let Some(hash) = self.hashes.remove(&path)
            {
                self.obsolete_pages.insert(path, hash);
            }
        }
        let authored_files: Vec<_> = sources.keys().map(|name| root.join(name)).collect();
        self.owned(inventory, json_bytes(&authored_files)?)?;
        let pages = root.join("pages.json");
        if !self.files.contains_key(&pages) && !destination(self.checkout, &pages)?.exists() {
            self.files.insert(pages, b"[]\n".to_vec());
            written.push("pages.json".to_owned());
        }
        Ok(written)
    }

    fn worker(&mut self) -> Result<Vec<String>, SiteError> {
        for home in ["app/page.tsx", "app/page.jsx", "app/page.ts", "app/page.js"] {
            let rel = Path::new(home);
            let path = destination(self.checkout, rel)?;
            if let Some(bytes) = existing(&path)? {
                if home != "app/page.tsx" || live::site_push::sha256_hex(&bytes) != STARTER_HOME {
                    return Err(conflict(&path));
                }
                self.remove_home = Some(rel.to_owned());
            }
        }
        for (rel, content) in [
            ("db/schema.ts", template::DB_SCHEMA_TS),
            ("app/api/_golf/auth.ts", template::API_AUTH_TS),
            ("app/api/runtime/route.ts", template::API_RUNTIME_ROUTE_TS),
            ("app/api/events/route.ts", template::API_EVENTS_ROUTE_TS),
            (
                "app/api/selection/route.ts",
                template::API_SELECTION_ROUTE_TS,
            ),
            ("app/api/presence/route.ts", template::API_PRESENCE_ROUTE_TS),
            ("app/api/blobs/[id]/route.ts", template::API_BLOBS_ROUTE_TS),
        ] {
            self.owned(Path::new(rel), content.as_bytes().to_vec())?;
        }
        let hosting = Path::new(".openai/hosting.json");
        let mut config: serde_json::Map<String, Value> =
            existing(&destination(self.checkout, hosting)?)?
                .map(|b| serde_json::from_slice(&b))
                .transpose()
                .map_err(io::Error::other)?
                .unwrap_or_default();
        config.remove("static");
        for (key, value) in [("d1", "DB"), ("r2", "BUCKET")] {
            if let Some(old) = config.get(key)
                && !old.is_null()
                && old.as_str() != Some(value)
            {
                return Err(conflict(&self.checkout.join(hosting)));
            }
            config.insert(key.to_owned(), json!(value));
        }
        self.files.insert(hosting.to_owned(), json_bytes(&config)?);
        let env = Path::new("cloudflare-env.d.ts");
        let mut types =
            String::from_utf8(existing(&destination(self.checkout, env)?)?.unwrap_or_default())
                .map_err(io::Error::other)?;
        if !types.contains("GOLF_WRITE_KEY_SHA256") {
            types.push_str(template::CLOUDFLARE_ENV_AUGMENT);
            self.files.insert(env.to_owned(), types.into_bytes());
        }
        let journal = Path::new("drizzle/meta/_journal.json");
        let mut meta: Value = existing(&destination(self.checkout, journal)?)?
            .map(|b| serde_json::from_slice(&b))
            .transpose()
            .map_err(io::Error::other)?
            .unwrap_or_else(|| json!({"version":"7","dialect":"sqlite","entries":[]}));
        for (name, sql) in [
            ("golf_events", template::MIGRATION_SQL),
            ("golf_selection", template::SELECTION_MIGRATION_SQL),
            ("golf_runtime", template::RUNTIME_MIGRATION_SQL),
            ("golf_presence", template::PRESENCE_MIGRATION_SQL),
            ("golf_pose", template::POSE_MIGRATION_SQL),
        ] {
            let entries = meta["entries"]
                .as_array_mut()
                .ok_or_else(|| conflict(&self.checkout.join(journal)))?;
            let existing_tag = entries.iter().find_map(|entry| {
                let tag = entry["tag"].as_str()?;
                let idx = entry["idx"].as_u64()?;
                (tag == format!("{idx:04}_{name}")).then_some(tag.to_owned())
            });
            let tag = if let Some(tag) = existing_tag {
                tag
            } else {
                let idx = entries
                    .iter()
                    .filter_map(|e| e["idx"].as_u64())
                    .max()
                    .map_or(0, |i| i + 1);
                let tag = format!("{idx:04}_{name}");
                entries.push(json!({"idx":idx,"version":"6","when":crate::project::now()*1000,"tag":tag,"breakpoints":true}));
                self.files.insert(journal.to_owned(), json_bytes(&meta)?);
                tag
            };
            self.owned(
                &Path::new("drizzle").join(format!("{tag}.sql")),
                sql.as_bytes().to_vec(),
            )?;
        }
        Ok(self
            .files
            .keys()
            .map(|rel| rel.display().to_string())
            .collect())
    }

    fn apply(self) -> Result<(), SiteError> {
        let record = destination(self.checkout, Path::new(INSTALL_RECORD))?;
        let mut files = self
            .files
            .into_iter()
            .map(|(rel, bytes)| (self.checkout.join(rel), bytes))
            .collect::<Vec<_>>();
        for (rel, hash) in self.obsolete_pages {
            let file = destination(self.checkout, &rel)?;
            if let Some(bytes) = existing(&file)?
                && live::site_push::sha256_hex(&bytes) == hash
            {
                fs::remove_file(file)?;
            }
        }
        files.push((record, json_bytes(&self.hashes)?));
        for (path, bytes) in files {
            let parent = path.parent().ok_or_else(|| conflict(&path))?;
            fs::create_dir_all(parent)?;
            let mut temp = tempfile::NamedTempFile::new_in(parent)?;
            std::io::Write::write_all(&mut temp, &bytes)?;
            temp.persist(path).map_err(|error| error.error)?;
        }
        if let Some(home) = self.remove_home {
            fs::remove_file(self.checkout.join(home))?;
        }
        Ok(())
    }
}

fn json_bytes(value: &impl serde::Serialize) -> io::Result<Vec<u8>> {
    let mut bytes = serde_json::to_vec_pretty(value).map_err(io::Error::other)?;
    bytes.push(b'\n');
    Ok(bytes)
}

const MAX_STATIC_FILE_BYTES: u64 = 25 * 1024 * 1024;

fn static_size_error(name: &str) -> SiteError {
    SiteError::Scaffold(format!(
        "Static Site assets are limited to 25 MiB: {name}. Use the live Site feed for larger assets."
    ))
}

fn check_static_size(name: &str, bytes: u64) -> Result<(), SiteError> {
    if bytes > MAX_STATIC_FILE_BYTES {
        return Err(static_size_error(name));
    }
    Ok(())
}

/// Exports the project catalog, geometry, report overlays and posted files for a static Site.
pub(crate) fn export_snapshot(project: &Project, assets_root: &Path) -> Result<Value, SiteError> {
    fs::create_dir_all(assets_root)?;
    let key =
        live::site_push::sha256_hex(assets_root.canonicalize()?.as_os_str().as_encoded_bytes());
    let records = project.root.join(".golf/static-exports");
    fs::create_dir_all(&records)?;
    let lock = fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(false)
        .open(records.join(format!("{key}.lock")))?;
    lock.lock()?;
    let stage = tempfile::Builder::new()
        .prefix(".golf-stage-")
        .tempdir_in(assets_root)?;
    let (mut result, owned) = stage_snapshot(project, stage.path())?;
    let journal = records.join(format!("{key}.json"));
    let state_path = destination(assets_root, Path::new("state.json"))?;
    let mut previous: BTreeMap<String, String> = match existing(&state_path)? {
        Some(bytes) => {
            let state: Value = serde_json::from_slice(&bytes).map_err(io::Error::other)?;
            serde_json::from_value(
                state
                    .get("static_files")
                    .cloned()
                    .unwrap_or_else(|| json!({})),
            )
            .map_err(io::Error::other)?
        }
        None => BTreeMap::new(),
    };
    if let Some(bytes) = existing(&journal)? {
        let pending: BTreeMap<String, String> =
            serde_json::from_slice(&bytes).map_err(io::Error::other)?;
        previous.extend(pending);
    }
    let mut pending = previous.clone();
    pending.extend(owned.clone());
    let mut record = tempfile::NamedTempFile::new_in(&records)?;
    serde_json::to_writer(&mut record, &pending).map_err(io::Error::other)?;
    record.persist(&journal).map_err(|error| error.error)?;

    let mut files: Vec<_> = owned
        .keys()
        .map(String::as_str)
        .filter(|name| *name != "golf/project.json")
        .collect();
    if owned.contains_key("golf/project.json") {
        files.push("golf/project.json");
    }
    files.push("state.json");
    for name in &files {
        destination(assets_root, Path::new(name))?;
    }
    for name in files {
        let dest = assets_root.join(name);
        let parent = dest.parent().ok_or_else(|| conflict(&dest))?;
        fs::create_dir_all(parent)?;
        fs::rename(stage.path().join(name), dest)?;
    }
    for (name, digest) in previous {
        let path = Path::new(&name);
        if owned.contains_key(&name)
            || !(name == "golf/project.json"
                || name.starts_with(crate::model_artifacts::MODEL_GEOMETRY_PREFIX)
                || name.starts_with("golf/geometry/")
                || name.starts_with("golf/overlays/")
                || name.starts_with("files/"))
            || !path
                .components()
                .all(|part| matches!(part, std::path::Component::Normal(_)))
        {
            continue;
        }
        let target = destination(assets_root, path)?;
        if target.is_file()
            && target.metadata()?.len() <= MAX_STATIC_FILE_BYTES
            && live::site_push::sha256_hex(&fs::read(&target)?) == digest
        {
            fs::remove_file(target)?;
        }
    }
    fs::remove_file(journal)?;
    result["assets_root"] = json!(assets_root);
    Ok(result)
}

fn stage_snapshot(
    project: &Project,
    assets_root: &Path,
) -> Result<(Value, BTreeMap<String, String>), SiteError> {
    let state_path = assets_root.join("state.json");
    let mut owned = BTreeMap::new();
    let mut live_state = live::static_snapshot(project)?;
    let mut result = json!({"assets_root":assets_root,"state":"state.json"});
    if let Some(catalog) = crate::model_artifacts::Catalog::read(&project.root)? {
        let mut files = Vec::new();
        for (url, asset) in catalog.assets() {
            let name = url.trim_start_matches('/');
            if owned.contains_key(name) {
                continue;
            }
            let copy_verified = |src: &Path,
                                 rel: &str,
                                 expected: &str,
                                 owned: &mut BTreeMap<String, String>|
             -> Result<(), SiteError> {
                let dest = destination(assets_root, Path::new(rel))?;
                let parent = dest.parent().ok_or_else(|| conflict(&dest))?;
                fs::create_dir_all(parent)?;
                let mut temp = tempfile::NamedTempFile::new_in(parent)?;
                let mut source = fs::File::open(src)?;
                io::copy(&mut source, &mut temp)?;
                temp.persist(&dest).map_err(|error| error.error)?;
                let digest = live::site_push::sha256_hex(&fs::read(&dest)?);
                crate::model_artifacts::check_public_digest(Some(expected), &digest)?;
                owned.insert(rel.to_owned(), digest);
                Ok(())
            };
            if let Some(page_files) = asset.page_files(MAX_STATIC_FILE_BYTES) {
                let page_files = page_files.map_err(|error| {
                    if error.kind() == io::ErrorKind::FileTooLarge {
                        static_size_error(url)
                    } else {
                        SiteError::from(error)
                    }
                })?;
                let index_src = crate::model_artifacts::page_file_path(
                    catalog.root(),
                    &page_files.index.sha256,
                );
                copy_verified(&index_src, name, &page_files.index.sha256, &mut owned)?;
                for part in &page_files.parts {
                    let part_rel = format!("files/{}", part.sha256);
                    if owned.contains_key(&part_rel) {
                        continue;
                    }
                    let part_src =
                        crate::model_artifacts::page_file_path(catalog.root(), &part.sha256);
                    copy_verified(&part_src, &part_rel, &part.sha256, &mut owned)?;
                }
                files.push(url);
                continue;
            }
            let dest = destination(assets_root, Path::new(name))?;
            let mut asset = asset.open(MAX_STATIC_FILE_BYTES).map_err(|error| {
                if error.kind() == io::ErrorKind::FileTooLarge {
                    static_size_error(url)
                } else {
                    SiteError::from(error)
                }
            })?;
            let parent = dest.parent().ok_or_else(|| conflict(&dest))?;
            fs::create_dir_all(parent)?;
            let mut temp = tempfile::NamedTempFile::new_in(parent)?;
            io::copy(&mut asset.file, &mut temp)?;
            temp.persist(&dest).map_err(|error| error.error)?;
            let digest = live::site_push::sha256_hex(&fs::read(&dest)?);
            crate::model_artifacts::check_public_digest(asset.sha256.as_deref(), &digest)?;
            owned.insert(name.to_owned(), digest);
            files.push(url);
        }
        let dest = destination(assets_root, Path::new("golf/project.json"))?;
        let parent = dest.parent().ok_or_else(|| conflict(&dest))?;
        fs::create_dir_all(parent)?;
        let mut temp = tempfile::NamedTempFile::new_in(parent)?;
        serde_json::to_writer(&mut temp, &catalog).map_err(io::Error::other)?;
        check_static_size("golf/project.json", temp.as_file().metadata()?.len())?;
        let digest = live::site_push::sha256_hex(&fs::read(temp.path())?);
        owned.insert("golf/project.json".to_owned(), digest);
        temp.persist(dest).map_err(|error| error.error)?;
        live_state["golf_host"] = json!("site");
        result["catalog"] = json!("golf/project.json");
        result["geometry"] = json!(files);
    }
    let mut file_blobs = Vec::new();
    let mut copied_files = BTreeMap::new();

    let copy_stored_blob = |label: &str, sha256: &str, bytes: u64| -> Result<bool, SiteError> {
        let path = format!("files/{sha256}");
        let src = match live::http::stored_file(project, sha256) {
            Ok(src) => src,
            Err(error) => {
                eprintln!("Golf Site snapshot: {label} {sha256} unavailable: {error}");
                return Ok(false);
            }
        };
        match fs::metadata(&src) {
            Ok(meta) if meta.len() == bytes => {}
            Ok(_) => {
                eprintln!("Golf Site snapshot: {label} {sha256} size mismatch");
                return Ok(false);
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                eprintln!("Golf Site snapshot: {label} {sha256} unavailable: {error}");
                return Ok(false);
            }
            Err(error) => return Err(error.into()),
        }
        check_static_size(&path, bytes)?;
        let dst = destination(assets_root, Path::new(&path))?;
        fs::create_dir_all(assets_root.join("files"))?;
        let copied = match fs::copy(src, &dst) {
            Ok(copied) => copied,
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                eprintln!("Golf Site snapshot: {label} {sha256} unavailable: {error}");
                return Ok(false);
            }
            Err(error) => return Err(error.into()),
        };
        let mut hash = sha2::Sha256::new();
        let mut source = fs::File::open(&dst)?;
        let mut buffer = [0; 64 * 1024];
        loop {
            let count = source.read(&mut buffer)?;
            if count == 0 {
                break;
            }
            hash.update(&buffer[..count]);
        }
        if copied != bytes || format!("{:x}", hash.finalize()) != sha256 {
            fs::remove_file(dst)?;
            eprintln!("Golf Site snapshot: {label} {sha256} does not match its reference");
            return Ok(false);
        }
        Ok(true)
    };

    for post in live_state["posts"].as_array().into_iter().flatten() {
        let (sha256, bytes) = match live::site_push::post_file(post) {
            Ok(Some(file)) => file,
            Ok(None) => continue,
            Err(error) => {
                eprintln!("Golf Site snapshot: post file unavailable: {error}");
                continue;
            }
        };
        if let Some(previous) = copied_files.get(&sha256) {
            if *previous != bytes {
                eprintln!("Golf Site snapshot: post file {sha256} has conflicting byte counts");
            }
            continue;
        }
        if !copy_stored_blob("post file", &sha256, bytes)? {
            continue;
        }
        let path = format!("files/{sha256}");
        owned.insert(path.clone(), sha256.clone());
        copied_files.insert(sha256.clone(), bytes);
        file_blobs.push(json!({"kind":"file","sha256":sha256,"bytes":bytes,"path":path}));
    }
    for diff in live_state["part_diffs"].as_array().into_iter().flatten() {
        for item in diff["files"].as_array().into_iter().flatten() {
            let Some(pair) = item.as_array().filter(|pair| pair.len() == 2) else {
                continue;
            };
            let (Some(sha256), Some(bytes)) = (
                pair[0].as_str().filter(|s| crate::page::valid_sha(s)),
                pair[1].as_u64(),
            ) else {
                continue;
            };
            let path = format!("files/{sha256}");
            if owned.contains_key(&path) {
                continue;
            }
            if copy_stored_blob("part diff file", sha256, bytes)? {
                owned.insert(path, sha256.to_owned());
            }
        }
    }
    live_state["blobs"] = json!(file_blobs);
    live_state["static_files"] = json!(owned);

    let state = json_bytes(&live_state)?;
    check_static_size("state.json", state.len() as u64)?;
    let mut snapshot = tempfile::NamedTempFile::new_in(assets_root)?;
    std::io::Write::write_all(&mut snapshot, &state)?;
    snapshot.persist(state_path).map_err(|error| error.error)?;
    Ok((result, owned))
}

fn init_checkout(
    project: &Project,
    checkout: &Path,
    runtime_dir: &Path,
    with_setup_check: bool,
    with_setup_diagnose: bool,
    snapshot: bool,
) -> Result<Value, SiteError> {
    let assets_root = static_root(checkout);
    let vinext = assets_root == checkout.join("public");
    let mut install = Install::new(checkout)?;
    let worker_files = if vinext {
        let package: Value = serde_json::from_slice(&fs::read(checkout.join("package.json"))?)
            .map_err(io::Error::other)?;
        if package["dependencies"]["vinext"].is_null()
            && package["devDependencies"]["vinext"].is_null()
        {
            return Err(SiteError::Scaffold(
                "The Worker scaffold requires a Vinext checkout.".to_owned(),
            ));
        }
        install.worker()?
    } else {
        Vec::new()
    };
    let rel_root = assets_root
        .strip_prefix(checkout)
        .map_err(io::Error::other)?;
    let viewer_files = install.viewer(rel_root, runtime_dir, &project.root.join("pages"))?;
    let mut copied_setup = BTreeMap::new();
    for (flag, folder) in [
        (with_setup_check, "setup-check"),
        (with_setup_diagnose, "setup-diagnose"),
    ] {
        if flag {
            copied_setup.insert(folder, install.setup_page(project, rel_root, folder)?);
        }
    }
    install.apply()?;
    let snapshot_info = if snapshot {
        Some(export_snapshot(project, &assets_root)?)
    } else {
        None
    };
    Ok(json!({
        "checkout": checkout,
        "mode": if vinext { "vinext" } else { "static" },
        "assets_root": assets_root,
        "worker_files": worker_files,
        "viewer_files": viewer_files,
        "setup_folders": copied_setup,
        "snapshot": snapshot_info,
    }))
}

fn reply(project: &Project, args: &Args) -> Result<Value, SiteError> {
    if let Some(command) = &args.command {
        let checkout = match command {
            SiteCommand::Init { checkout, .. }
            | SiteCommand::SetupPage { checkout, .. }
            | SiteCommand::Snapshot { checkout } => checkout,
        };
        if project
            .root
            .join(".golf-private")
            .symlink_metadata()
            .is_ok()
            && let Ok(checkout) = checkout.canonicalize()
            && project.root.canonicalize()?.starts_with(checkout)
        {
            return Err(SiteError::Scaffold("The Site checkout contains the project's private credential directory. Use a separate Site checkout.".into()));
        }
        return match command {
            SiteCommand::Init {
                checkout,
                with_setup_check,
                with_setup_diagnose,
                snapshot,
            } => {
                let runtime = crate::runtime::Runtime::installed().map_err(io::Error::other)?;
                let assets = runtime.assets()?;
                init_checkout(
                    project,
                    checkout,
                    &assets,
                    *with_setup_check,
                    *with_setup_diagnose,
                    *snapshot,
                )
            }
            SiteCommand::SetupPage { checkout, folder } => {
                let mut install = Install::new(checkout)?;
                let root = static_root(checkout);
                let rel = root.strip_prefix(checkout).map_err(io::Error::other)?;
                let dst = install.setup_page(project, rel, folder)?;
                install.apply()?;
                Ok(json!({"setup_page": dst}))
            }
            SiteCommand::Snapshot { checkout } => {
                let assets_root = static_root(checkout);
                export_snapshot(project, &assets_root)
            }
        };
    }
    match (&args.record, &args.name) {
        _ if args.forget => {
            let lock = project.lock()?;
            let forgotten = project.read()?.chatgpt_site;
            project.write_site(&lock, None)?;
            let mut reply = unrecorded(project);
            reply["forgot"] = json!(forgotten);
            Ok(reply)
        }
        (Some(project_id), Some(name)) => {
            let site = ChatgptSite {
                project_id: project_id.clone(),
                name: name.clone(),
                url: args.url.clone(),
                other: serde_json::Map::new(),
            };
            record(project, site, args.replace).map(|replaced| {
                let stored = recorded(&project.root);
                let mut reply = json!({"chatgpt_site": stored, "pages": PAGES});
                if let Some(old) = replaced {
                    reply["tell_user"] = Value::from(format!(
                        "The old Site, {}, still exists in your account with its pages; you can \
                         delete it from your Sites.",
                        old.name
                    ));
                    reply["replaced"] = json!(old);
                }
                reply
            })
        }
        _ => project
            .read()
            .map(|file| match file.chatgpt_site {
                Some(site) => json!({
                    "chatgpt_site": site,
                    "pages": PAGES,
                    "hint": "Edit pages/index.html and nested pages, then prepare the checkout with golf site init . before deploying. Connect golf live to send geometry and report updates.",
                }),
                None => unrecorded(project),
            })
            .map_err(SiteError::from),
    }
}

pub(crate) fn run(project: &Project, args: &Args) -> ExitCode {
    match reply(project, args) {
        Ok(reply) => {
            println!("{reply:#}");
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("golf: {e}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::PathBuf;

    use super::*;

    fn site(project_id: &str, name: &str) -> ChatgptSite {
        ChatgptSite {
            project_id: project_id.to_owned(),
            name: name.to_owned(),
            url: None,
            other: serde_json::Map::new(),
        }
    }

    #[test]
    fn published_png_omits_pick_metadata_without_touching_the_source() {
        let temp = tempfile::tempdir().expect("project");
        let pages = temp.path().join("pages");
        let checkout = temp.path().join("site");
        let assets = temp.path().join("assets");
        crate::runtime::test_assets(&assets);
        fs::create_dir(&pages).expect("pages");
        fs::create_dir(&checkout).expect("site");
        let (png, private) = crate::pick_png::fixture();
        fs::write(pages.join("index.html"), "home").expect("index");
        fs::write(pages.join("view.png"), &private).expect("view");
        let mut install = Install::new(&checkout).expect("installer");
        install
            .viewer_with_runtime(
                Path::new(""),
                &assets,
                &pages,
                &crate::runtime::Runtime::Bundled,
            )
            .expect("viewer");
        install.apply().expect("publish");
        assert_eq!(fs::read(checkout.join("view.png")).expect("public"), png);
        assert_eq!(fs::read(pages.join("view.png")).expect("source"), private);
    }

    #[test]
    fn a_recorded_site_is_replaced_only_when_asked() {
        let base = std::env::var_os("TMPDIR").map_or_else(std::env::temp_dir, PathBuf::from);
        let dir = base.join(format!("golf-live-site-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("a scratch folder");
        let project = Project::new(&dir);
        let first = site("appgprj_1", "golf-bracket");
        assert_eq!(
            record(&project, first.clone(), false).expect("recorded"),
            None
        );
        assert_eq!(record(&project, first.clone(), false).expect("again"), None);

        // Recording a URL for the same project_id updates it without --replace.
        let with_url = ChatgptSite {
            url: Some("https://golf-bracket.chatgpt.site/".to_owned()),
            ..first.clone()
        };
        assert_eq!(
            record(&project, with_url, false).expect("url updated"),
            None
        );
        assert_eq!(
            recorded(&dir).and_then(|s| s.url),
            Some("https://golf-bracket.chatgpt.site".to_owned())
        );
        // Re-recording without url keeps the recorded url.
        assert_eq!(
            record(&project, first.clone(), false).expect("keeps url"),
            None
        );
        assert_eq!(
            recorded(&dir).and_then(|s| s.url),
            Some("https://golf-bracket.chatgpt.site".to_owned())
        );

        let refused = record(&project, site("appgprj_2", "golf-bracket-2"), false);
        assert!(
            matches!(refused, Err(SiteError::Another(old)) if old.project_id == first.project_id)
        );

        assert_eq!(
            recorded(&dir).expect("original record").project_id,
            first.project_id
        );
        let replaced = record(&project, site("appgprj_2", "golf-bracket-2"), true);
        assert!(matches!(replaced, Ok(Some(old)) if old.project_id == first.project_id));
        let kept: Value = serde_json::from_str(
            &fs::read_to_string(dir.join(SITE_MANIFEST)).expect("the Site manifest"),
        )
        .expect("JSON");
        assert_eq!(
            kept,
            json!({"project_id": "appgprj_2", "name": "golf-bracket-2"})
        );

        assert!(matches!(
            record(&project, site("appgprj 3", "x"), true),
            Err(SiteError::NotAName(_))
        ));
        assert!(matches!(
            record(
                &project,
                ChatgptSite {
                    url: Some("http://insecure.example".to_owned()),
                    ..site("appgprj_2", "golf-bracket-2")
                },
                false
            ),
            Err(SiteError::InvalidUrl(_))
        ));
        fs::remove_dir_all(dir).expect("the scratch folder is removed");
    }

    #[test]
    fn meaningful_project_names_are_normalized_and_opaque_folder_ids_are_flagged() {
        let base = std::env::var_os("TMPDIR").map_or_else(std::env::temp_dir, PathBuf::from);
        let top = base.join(format!("golf-live-site-name-{}", std::process::id()));
        let _ = fs::remove_dir_all(&top);
        let named = |folder: &str| {
            let dir = top.join(folder);
            fs::create_dir_all(&dir).expect("a project folder");
            Project::new(dir)
        };
        let specific_cases = [
            ("Bracket Redesign", "bracket-redesign-golf"),
            ("bracket_v2.1 (final)", "bracket-v2-1-final-golf"),
            // A name Sites takes starts with a letter.
            ("2026 Bracket", "golf-2026-bracket"),
            ("3d--print", "golf-3d-print"),
            (
                "long-name-long-name-long-name-long-name-long-name",
                "long-name-long-name-long-name-long-name-golf",
            ),
            ("bracket-golf", "bracket-golf"),
        ];
        for (folder, expected) in specific_cases {
            let suggested = suggest(&named(folder));
            assert!(suggested.specific, "{folder:?} should be specific");
            assert_eq!(suggested.slug, expected, "{folder:?}");
            // A lower-case letter, then lower-case letters, digits and single hyphens.
            let words = suggested.slug.split('-').collect::<Vec<_>>();
            assert!(
                suggested.slug.starts_with(|c: char| c.is_ascii_lowercase())
                    && words.iter().all(|word| {
                        !word.is_empty()
                            && word
                                .bytes()
                                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
                    }),
                "{}",
                suggested.slug
            );
        }

        // Opaque workspace IDs and generic folder names are flagged as non-specific so the agent
        // suggests a meaningful name instead of creating `golf-75e38d289984`.
        for opaque in [
            "75e38d289984",
            "a1b2c3d4",
            "550e8400-e29b-41d4-a716-446655440000",
            "workspace",
            "project",
            "work-75e38d289984",
            "codex-123456",
            "---",
            "12345678",
        ] {
            let suggested = suggest(&named(opaque));
            assert!(
                !suggested.specific,
                "{opaque:?} should be flagged as non-specific"
            );
            let q = question(&suggested);
            assert!(
                !q.contains(&format!("named {opaque}"))
                    && !q.contains(&format!("golf-{opaque}"))
                    && !q.contains(&format!("{opaque}-golf")),
                "question must not propose opaque folder {opaque:?}: {q}"
            );
            assert!(
                q.contains("what name would you like"),
                "question should invite the user to name the Site"
            );
        }

        // The name in the project file comes before an opaque folder name.
        let project = named("75e38d289984");
        project
            .update(|state| state.other.insert("name".into(), json!("Gearbox Housing")))
            .expect("a project file");
        let suggested = suggest(&project);
        assert!(suggested.specific);
        assert_eq!(suggested.slug, "gearbox-housing-golf");
        assert!(question(&suggested).contains("named gearbox-housing-golf in your account"));
        assert!(question(&suggested).contains("would you like a different name"));
        fs::remove_dir_all(top).expect("the scratch folder is removed");
    }

    #[test]
    fn with_no_site_golf_gives_the_name_and_the_question() {
        let base = std::env::var_os("TMPDIR").map_or_else(std::env::temp_dir, PathBuf::from);
        let dir = base.join(format!("golf-live-site-ask-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let root = dir.join("bracket");
        fs::create_dir_all(&root).expect("a project folder");
        let project = Project::new(&root);
        let asked = |forget: bool| {
            let args = Args {
                command: None,
                record: None,
                name: None,
                url: None,
                replace: false,
                forget,
            };
            reply(&project, &args).expect("golf site's reply")
        };
        let suggested = suggest(&project);
        let none = json!({
            "chatgpt_site": null,
            "pages": PAGES,
            "name": "bracket-golf",
            "name_guidance": name_guidance(&suggested),
            "ask_user": question(&suggested),
        });
        assert_eq!(asked(false), none);
        assert_eq!(recorded(&root), None);
        let first = site("appgprj_1", "bracket-golf");
        record(&project, first.clone(), false).expect("recorded");
        assert_eq!(recorded(&root), Some(first.clone()));
        assert_eq!(asked(false)["chatgpt_site"], json!(first));
        assert_eq!(asked(false)["pages"], json!(PAGES));

        // A Site that no longer exists is forgotten, and golf asks again before a new one.
        let mut forgot = none.clone();
        forgot["forgot"] = json!(first);
        assert_eq!(asked(true), forgot);
        assert_eq!(recorded(&root), None);
        assert_eq!(asked(false), none);
        fs::remove_dir_all(dir).expect("the scratch folder is removed");
    }

    #[test]
    fn legacy_setup_home_can_upgrade_without_a_manifest() {
        let temp = tempfile::tempdir().expect("tempdir");
        let root = temp.path().join("dist");
        fs::create_dir(&root).expect("legacy static Site");
        let home = root.join("index.html");
        let rel = Path::new("dist/index.html");
        for newline in ["", "\n"] {
            fs::write(
                &home,
                format!("<!doctype html><title>golf pages</title><p>No pages yet.</p>{newline}"),
            )
            .expect("placeholder");
            let mut install = Install::new(temp.path()).expect("legacy Site");
            install
                .owned(rel, b"viewer".to_vec())
                .expect("recognized placeholder");
        }
        fs::write(&home, "<p>No pages yet.</p>").expect("custom home");
        let mut install = Install::new(temp.path()).expect("legacy Site");
        assert!(install.owned(rel, b"viewer".to_vec()).is_err());
        assert_eq!(
            fs::read_to_string(home).expect("preserved custom home"),
            "<p>No pages yet.</p>"
        );
    }

    #[test]
    fn refresh_a_legacy_diagnosis_with_a_new_seed_and_transfer() {
        let temp = tempfile::tempdir().expect("tempdir");
        let project = Project::new(temp.path().join("project"));
        let checkout = temp.path().join("site");
        let dist = Path::new("dist");
        let old = checkout.join(dist).join("setup-diagnose");
        let src = project.out().join("setup-diagnose");
        fs::create_dir_all(&src).expect("new diagnosis");
        fs::create_dir_all(&old).expect("legacy diagnosis");
        for path in [&old, &src] {
            fs::write(path.join("index.html"), "diagnose").expect("entry");
        }
        let transfer = b"old";
        let old_data = "window.GOLF_SETUP_DIAGNOSE = {\"code\":\"190057\",\"seed\":1,\"transfer\":{\"bytes\":3,\"fnv\":\"bd2b9bd6\"}};\n";
        fs::write(old.join("data.js"), old_data).expect("old data");
        fs::write(old.join("model.golf-transfer"), transfer).expect("old transfer");
        fs::write(old.join("model.golf-transfer.b64.txt"), "b2xk\n").expect("old encoding");
        for (file, bytes) in [
            ("data.js", "updated"),
            ("model.golf-transfer", "new"),
            ("model.golf-transfer.b64.txt", "bmV3\n"),
        ] {
            fs::write(src.join(file), bytes).expect("new assets");
        }
        let refresh = || -> Result<(), SiteError> {
            let mut install = Install::new(&checkout)?;
            install.setup_page(&project, dist, "setup-diagnose")?;
            install.apply()
        };
        fs::write(old.join("data.js"), format!("{old_data}custom();")).expect("custom data");
        assert!(refresh().is_err());
        assert_eq!(
            fs::read(old.join("model.golf-transfer")).expect("unchanged transfer"),
            transfer
        );
        assert_eq!(
            fs::read_to_string(old.join("data.js")).expect("preserved"),
            format!("{old_data}custom();")
        );
        fs::write(old.join("data.js"), old_data).expect("restore original");
        refresh().expect("refresh without prior ownership record");
        assert_eq!(
            fs::read(old.join("model.golf-transfer")).expect("updated transfer"),
            b"new"
        );
        assert_eq!(
            fs::read_to_string(old.join("data.js")).expect("updated data"),
            "updated"
        );
    }

    #[test]
    fn legacy_index_matches_the_actual_page_list_only() {
        let temp = tempfile::tempdir().expect("tempdir");
        let manifest = temp.path().join("pages.json");
        fs::write(
            &manifest,
            r#"[
  {
    "id": "part-a",
    "title": "Slot & bore's width",
    "added": "2026-11-27T00:00:01"
  }
]"#,
        )
        .expect("manifest");
        let index = r#"<!doctype html>
<html lang="en">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>golf pages</title>
<style>body{font:16px/1.5 system-ui,sans-serif;max-width:40rem;margin:2rem auto;padding:0 1rem}small{color:#666}</style>
</head>
<body>
<h1>golf pages</h1>
<p>Newest first.</p>
<ul>
    <li><a href="part-a/">Slot &amp; bore&#x27;s width</a> <small>2026-11-27</small></li>
</ul>
</body>
</html>
"#;
        assert!(legacy_page_list(&manifest, index.as_bytes()).expect("old page"));
        let custom = index.replace("<h1>golf pages</h1>", "<h1>Our custom home</h1>");
        assert!(!legacy_page_list(&manifest, custom.as_bytes()).expect("custom page"));
    }

    #[test]
    fn snapshot_copies_current_post_files_and_describes_blobs() {
        let folder = tempfile::tempdir().expect("project and checkout");
        let project = Project::new(folder.path().join("project"));
        let bytes = b"recording bytes";
        let digest = live::site_push::sha256_hex(bytes);
        let files = project.out().join("files");
        fs::create_dir_all(&files).expect("file storage");
        fs::write(files.join(&digest), bytes).expect("post file");
        live::headless::post(
            &project.root,
            json!({"name":"simulation","value":{"file":{"sha256":digest,"bytes":bytes.len(),"format":"golf-system-recording"}}}),
        )
        .expect("post without live server");
        fs::write(
            project.root.join("pyproject.toml"),
            "[tool.golf]\ndefault = 'stand'\n[tool.golf.models]\nstand = 'build/stand'\n",
        )
        .expect("project configuration");
        let output = folder.path().join("site");
        export_snapshot(&project, &output).expect("export snapshot");
        assert!(output.join("golf/project.json").is_file());
        let state: Value =
            serde_json::from_slice(&fs::read(output.join("state.json")).expect("snapshot"))
                .expect("snapshot JSON");
        assert_eq!(
            state["blobs"],
            json!([{"kind":"file","sha256":digest,"bytes":bytes.len(),"path":format!("files/{digest}")}])
        );
        assert_eq!(
            fs::read(output.join("files").join(&digest)).expect("copied file"),
            bytes
        );
        assert_eq!(state["posts"][0]["value"]["file"]["sha256"], digest);
    }

    #[test]
    fn snapshot_writes_model_index_and_parts_and_cleans_up_replaced_parts() {
        use crate::model_artifacts::fixture;

        let folder = tempfile::tempdir().expect("project and site");
        let root = folder.path().join("project");
        fs::create_dir_all(&root).expect("project dir");
        fixture::configure(&root);
        let model_dir = root.join("build/stand");
        let first_group = fixture::box_group("first");
        let first_fp = fixture::save(&model_dir, &first_group, b"first");
        let first_split = fixture::expected_split(&first_group);
        let first_part_sha = first_split.parts[0].0.clone();

        let project = Project::new(&root);
        let output = folder.path().join("site");
        export_snapshot(&project, &output).expect("first snapshot");
        let first_index_rel = format!("golf/models/{first_fp}.golf-index");
        assert_eq!(
            fs::read(output.join(&first_index_rel)).expect("first index"),
            first_split.index
        );
        assert_eq!(
            fs::read(output.join("files").join(&first_part_sha)).expect("first part"),
            first_split.parts[0].1
        );

        let mut other_part = golf::modelling_api::Part::cuboid(4., 5., 6., None).expect("box");
        other_part.set_name("other").expect("name other");
        let second_group = golf::modelling_api::AssemblyModel {
            parts: vec![std::sync::Arc::new(other_part)],
            layout: fixture::box_group("second").layout,
        };
        let second_fp = fixture::save(&model_dir, &second_group, b"second");
        let second_split = fixture::expected_split(&second_group);
        let second_part_sha = second_split.parts[0].0.clone();
        assert_ne!(first_part_sha, second_part_sha);

        export_snapshot(&project, &output).expect("second snapshot");
        assert!(!output.join(&first_index_rel).exists());
        assert!(!output.join("files").join(&first_part_sha).exists());
        assert_eq!(
            fs::read(output.join(format!("golf/models/{second_fp}.golf-index")))
                .expect("second index"),
            second_split.index
        );
        assert_eq!(
            fs::read(output.join("files").join(&second_part_sha)).expect("second part"),
            second_split.parts[0].1
        );
    }

    #[test]
    fn rejected_snapshot_preserves_the_previous_public_files() {
        let scratch = tempfile::tempdir().expect("project");
        let project = Project::new(scratch.path().join("project"));
        let out = scratch.path().join("site");
        let files = project.out().join("files");
        fs::create_dir_all(&files).expect("attachments");
        export_snapshot(&project, &out).expect("first snapshot");
        let previous = fs::read(out.join("state.json")).expect("published state");
        let bytes = MAX_STATIC_FILE_BYTES + 1;
        let hash = "a".repeat(64);
        fs::File::create(files.join(&hash))
            .expect("attachment")
            .set_len(bytes)
            .expect("sparse attachment");
        live::headless::post(
            &project.root,
            json!({"name":"large","value":{"file":{"sha256":hash,"bytes":bytes}}}),
        )
        .expect("post");
        assert!(
            export_snapshot(&project, &out)
                .expect_err("oversize recording")
                .to_string()
                .contains("25 MiB")
        );
        assert_eq!(
            fs::read(out.join("state.json")).expect("unchanged state"),
            previous
        );
        assert!(!out.join("files").join(hash).exists());
    }

    #[test]
    fn static_asset_limit_includes_exactly_25_mib() {
        assert!(check_static_size("golf/project.json", MAX_STATIC_FILE_BYTES).is_ok());
        assert!(check_static_size("files/recording", MAX_STATIC_FILE_BYTES + 1).is_err());
    }

    #[test]
    fn snapshot_keeps_posts_when_files_are_missing_malformed_or_too_large() {
        let folder = tempfile::tempdir().expect("project and checkout");
        let project = Project::new(folder.path().join("project"));
        let digest = live::site_push::sha256_hex(b"oversize");
        for (name, value) in [
            (
                "missing",
                json!({"file":{"sha256":live::site_push::sha256_hex(b"missing"),"bytes":7}}),
            ),
            ("malformed", json!({"file":"wrong"})),
            (
                "oversize",
                json!({"file":{"sha256":digest,"bytes":live::site_push::MAX_FILE_BYTES+1}}),
            ),
            ("findings", json!(42)),
        ] {
            live::headless::post(&project.root, json!({"name":name,"value":value})).expect("post");
        }
        let output = folder.path().join("site");
        export_snapshot(&project, &output).expect("snapshot with unavailable files");
        let state: Value =
            serde_json::from_slice(&fs::read(output.join("state.json")).expect("snapshot"))
                .expect("JSON");
        assert_eq!(state["blobs"], json!([]));
        assert_eq!(state["posts"].as_array().expect("posts").len(), 4);
        assert!(
            state["posts"]
                .as_array()
                .expect("posts")
                .iter()
                .any(|post| post["name"] == "findings" && post["value"] == 42)
        );
    }

    #[test]
    fn site_init_scaffolds_vinext_worker_and_preserves_existing_pages() {
        let base = std::env::var_os("TMPDIR").map_or_else(std::env::temp_dir, PathBuf::from);
        let dir = base.join(format!("golf-live-site-init-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let project_dir = dir.join("bracket");
        let checkout = dir.join("site-checkout");
        let runtime = dir.join("runtime");
        fs::create_dir_all(project_dir.join(".golf/live/setup-check")).expect("setup-check");
        fs::write(
            project_dir.join(".golf/live/setup-check/index.html"),
            "<!doctype html><title>check</title>",
        )
        .expect("check page");
        fs::write(
            project_dir.join(".golf/live/setup-check/check-abc.js"),
            "window.CHECK = 1;",
        )
        .expect("check script");

        // Fake runtime assets.
        fs::create_dir_all(&runtime).expect("runtime");
        fs::write(
            runtime.join("stage.html"),
            "<html lang=\"en\"><div id=\"stage\"></div><script type=\"module\" src=\"./stage.js\"></script></body>",
        )
        .expect("stage.html");
        fs::write(
            runtime.join("stage.js"),
            "import './golf-feed.js'; import './components/viewer.js';",
        )
        .expect("stage.js");
        fs::create_dir_all(runtime.join("components")).expect("components");
        fs::write(
            runtime.join("components/viewer.js"),
            "import '../cinema.js'; import './selection.js';",
        )
        .expect("viewer.js");
        fs::write(runtime.join("components/selection.js"), "selection.js").expect("selection.js");
        fs::write(runtime.join("components/revisions.js"), "revisions.js").expect("revisions.js");
        fs::write(
            runtime.join("components/assembly-comparison.js"),
            "assembly-comparison.js",
        )
        .expect("assembly-comparison.js");
        for name in [
            "cinema.js",
            "golf-feed.js",
            "selection.js",
            "render-capture.js",
            "camera-move.js",
            "live-scan.js",
            "follow.js",
            "history.js",
            "model-state.js",
        ] {
            fs::write(runtime.join(name), name).expect("runtime asset");
        }

        // Fake Vinext starter checkout with a legacy `static` key and an existing sub-page.
        fs::create_dir_all(checkout.join(".openai")).expect(".openai");
        fs::create_dir_all(checkout.join("app")).expect("app");
        fs::create_dir_all(checkout.join("public/2026-11-26-review")).expect("subpage");
        fs::write(
            checkout.join("package.json"),
            r#"{"dependencies":{"vinext":"1.0.0"}}"#,
        )
        .expect("package.json");
        fs::write(
            checkout.join("app/page.tsx"),
            "export default function Home() {}",
        )
        .expect("page");
        fs::write(
            checkout.join(".openai/hosting.json"),
            r#"{"project_id": "appgprj_1", "static": {"directory": "dist"}}"#,
        )
        .expect("hosting.json");
        fs::write(
            checkout.join("public/pages.json"),
            r#"[{"id": "2026-11-26-review", "title": "Existing Review"}]"#,
        )
        .expect("pages.json");
        fs::write(
            checkout.join("public/2026-11-26-review/index.html"),
            "<!doctype html><title>Existing Review</title>",
        )
        .expect("subpage html");

        let project = Project::new(&project_dir);
        assert!(init_checkout(&project, &checkout, &runtime, true, false, true).is_err());
        assert_eq!(
            fs::read_to_string(checkout.join("app/page.tsx")).expect("custom home"),
            "export default function Home() {}"
        );
        assert!(!checkout.join("db/schema.ts").exists());
        fs::remove_file(checkout.join("app/page.tsx")).expect("owner moved custom home");
        let result = init_checkout(&project, &checkout, &runtime, true, false, true).expect("init");
        assert_eq!(result["mode"], "vinext");
        assert!(!checkout.join("app/page.tsx").exists());

        // .openai/hosting.json keeps project_id, removes static, adds DB and BUCKET.
        let hosting: Value = serde_json::from_str(
            &fs::read_to_string(checkout.join(".openai/hosting.json")).expect("hosting.json"),
        )
        .expect("json");
        assert_eq!(hosting["project_id"], "appgprj_1");
        assert!(hosting.get("static").is_none());
        assert_eq!(hosting["d1"], "DB");
        assert_eq!(hosting["r2"], "BUCKET");

        // Worker routes, Drizzle schema/migration, and cloudflare-env.d.ts exist.
        assert!(checkout.join("db/schema.ts").is_file());
        assert!(checkout.join("app/api/events/route.ts").is_file());
        assert!(checkout.join("app/api/selection/route.ts").is_file());
        assert!(checkout.join("app/api/runtime/route.ts").is_file());
        assert!(checkout.join("drizzle/0002_golf_runtime.sql").is_file());
        assert!(checkout.join("drizzle/0001_golf_selection.sql").is_file());
        assert!(checkout.join("app/api/presence/route.ts").is_file());
        assert!(checkout.join("drizzle/0003_golf_presence.sql").is_file());
        assert!(checkout.join("app/api/blobs/[id]/route.ts").is_file());
        assert!(checkout.join("drizzle/0000_golf_events.sql").is_file());
        assert!(
            fs::read_to_string(checkout.join("cloudflare-env.d.ts"))
                .expect("dts")
                .contains("GOLF_WRITE_KEY_SHA256")
        );

        // Root viewer, existing sub-page, pages.json, setup-check and state.json all present.
        let index = fs::read_to_string(checkout.join("public/index.html")).expect("index.html");
        assert!(index.contains("data-live-mode=\"site\""));
        assert!(index.contains("src=\"./viewer/stage.js\""));
        assert!(index.contains("id=\"stage\""));
        assert!(!index.contains("live.html"));
        assert!(!checkout.join("public/live.html").exists());
        assert!(checkout.join("public/viewer/stage.js").is_file());
        assert!(checkout.join("public/viewer/history.js").is_file());
        assert!(
            checkout
                .join("public/viewer/components/viewer.js")
                .is_file()
        );
        assert!(checkout.join("public/viewer/cinema.js").is_file());
        assert!(checkout.join("public/viewer/golf-feed.js").is_file());
        assert!(checkout.join("public/setup-check/check-abc.js").is_file());
        assert!(
            checkout
                .join("public/2026-11-26-review/index.html")
                .is_file()
        );
        assert!(
            fs::read_to_string(checkout.join("public/pages.json"))
                .expect("pages.json")
                .contains("Existing Review")
        );
        assert!(checkout.join("public/state.json").is_file());

        // An existing checkout with only the events migration receives the new table.
        let journal_path = checkout.join("drizzle/meta/_journal.json");
        let mut older: Value = serde_json::from_slice(&fs::read(&journal_path).expect("journal"))
            .expect("old journal");
        older["entries"]
            .as_array_mut()
            .expect("entries")
            .truncate(1);
        fs::write(
            &journal_path,
            json_bytes(&older).expect("old journal bytes"),
        )
        .expect("restore old journal");
        for later in [
            "0001_golf_selection",
            "0002_golf_runtime",
            "0003_golf_presence",
            "0004_golf_pose",
        ] {
            fs::remove_file(checkout.join(format!("drizzle/{later}.sql")))
                .expect("remove a later migration");
        }
        init_checkout(&project, &checkout, &runtime, true, false, false).expect("upgrade Site");
        assert!(checkout.join("drizzle/0001_golf_selection.sql").is_file());
        assert!(checkout.join("drizzle/0003_golf_presence.sql").is_file());
        // Re-running init is idempotent (no duplicate Drizzle journal entry).
        init_checkout(&project, &checkout, &runtime, true, false, false).expect("re-init");
        let journal: Value = serde_json::from_str(
            &fs::read_to_string(checkout.join("drizzle/meta/_journal.json")).expect("journal"),
        )
        .expect("json");
        assert_eq!(journal["entries"].as_array().map(Vec::len), Some(5));

        fs::write(checkout.join("db/schema.ts"), "custom schema").expect("edit schema");
        let before = fs::read(checkout.join("public/index.html")).expect("before");
        assert!(init_checkout(&project, &checkout, &runtime, false, false, false).is_err());
        assert_eq!(
            fs::read(checkout.join("public/index.html")).expect("after"),
            before
        );
        assert_eq!(
            fs::read_to_string(checkout.join("db/schema.ts")).expect("schema"),
            "custom schema"
        );
        fs::write(
            project.out().join("setup-check/index.html"),
            "updated check",
        )
        .expect("new check");
        let refresh = Args {
            command: Some(SiteCommand::SetupPage {
                checkout: checkout.clone(),
                folder: "setup-check".into(),
            }),
            record: None,
            name: None,
            url: None,
            replace: false,
            forget: false,
        };
        let sibling = checkout.join("public/setup-check/owner-notes.txt");
        fs::write(&sibling, "hand written").expect("custom sibling");
        reply(&project, &refresh).expect("refresh custom site");
        assert_eq!(
            fs::read_to_string(checkout.join("db/schema.ts")).expect("custom schema"),
            "custom schema"
        );
        assert_eq!(
            fs::read_to_string(checkout.join("public/setup-check/index.html"))
                .expect("updated check"),
            "updated check"
        );
        assert_eq!(
            fs::read_to_string(&sibling).expect("sibling"),
            "hand written"
        );
        fs::write(
            checkout.join("public/setup-check/index.html"),
            "hand written home",
        )
        .expect("custom check");
        assert!(reply(&project, &refresh).is_err());
        assert_eq!(
            fs::read_to_string(checkout.join("public/setup-check/index.html")).expect("home"),
            "hand written home"
        );
        let authored = project.root.join("pages");
        fs::create_dir_all(&authored).expect("authored pages");
        for page in ["index.html", "old.html", "custom.html"] {
            fs::write(authored.join(page), page).expect("source");
        }
        let install_pages = || {
            let mut install = Install::new(&checkout).expect("installed files");
            install
                .viewer(Path::new("public"), &runtime, &authored)
                .expect("stage pages");
            install.apply().expect("install pages");
        };
        install_pages();
        fs::remove_file(authored.join("old.html")).expect("remove page source");
        fs::remove_file(authored.join("custom.html")).expect("remove custom page source");
        let custom = checkout.join("public/custom.html");
        fs::write(&custom, "owner edits").expect("customized public page");
        install_pages();
        assert!(!checkout.join("public/old.html").exists());
        assert_eq!(
            fs::read_to_string(custom).expect("custom page"),
            "owner edits"
        );
        fs::remove_dir_all(dir).expect("cleanup");
    }

    #[test]
    fn snapshot_copies_part_diff_files_from_page_files_and_keeps_part_diffs_done() {
        use crate::model_artifacts::fixture;

        let folder = tempfile::tempdir().expect("project and site");
        let root = folder.path().join("project");
        fs::create_dir_all(&root).expect("project dir");
        fixture::configure(&root);
        let model_dir = root.join("build/stand");
        let group = fixture::box_group("stand");
        let fp = fixture::save(&model_dir, &group, b"stand-diff-export");
        let split = fixture::expected_split(&group);
        let new_part_sha = split.parts[0].0.clone();

        let change_idx = b"exported-change-index";
        let before_part = b"exported-before-part";
        let added_part = b"exported-added-part";
        let change_idx_sha = live::site_push::sha256_hex(change_idx);
        let before_sha = live::site_push::sha256_hex(before_part);
        let added_sha = live::site_push::sha256_hex(added_part);
        for (sha, bytes) in [
            (&change_idx_sha, change_idx.as_slice()),
            (&before_sha, before_part.as_slice()),
            (&added_sha, added_part.as_slice()),
        ] {
            crate::model_artifacts::write_page_file(&root, sha, bytes).expect("write page file");
        }

        let live = live::Live::new(Project::new(&root));
        live.load_log().expect("load log");
        let run = live
            .before("build", &json!({}), None)
            .expect("begin")
            .expect("run id");
        live.part_diff(
            run,
            "stand",
            json!({
                "fingerprint": fp,
                "change": "changed",
                "old": before_sha,
                "new": new_part_sha,
                "uses": [[0, 0]],
                "blob": change_idx_sha,
                "files": [
                    [change_idx_sha, change_idx.len()],
                    [before_sha, before_part.len()],
                    [added_sha, added_part.len()],
                ],
                "method": "exact",
                "added_mm3": 15.0,
                "removed_mm3": 0.0,
                "ignored": 0,
                "name": "stand.top",
            }),
        )
        .expect("part_diff");
        live.part_diff_done(run, "stand", &fp, false)
            .expect("part_diff_done");
        let mut outcome = crate::server::Outcome {
            value: json!({"artifact": "stand", "fingerprint": fp}),
            error: false,
            images: vec![],
        };
        live.after(
            Some(run),
            &mut outcome,
            &std::sync::atomic::AtomicBool::new(false),
        );

        let output = folder.path().join("site");
        export_snapshot(&Project::new(&root), &output).expect("export snapshot");
        assert_eq!(
            fs::read(output.join("files").join(&change_idx_sha)).expect("change index copied"),
            change_idx
        );
        assert_eq!(
            fs::read(output.join("files").join(&before_sha)).expect("before part copied"),
            before_part
        );
        assert_eq!(
            fs::read(output.join("files").join(&added_sha)).expect("added part copied"),
            added_part
        );
        let state: Value =
            serde_json::from_slice(&fs::read(output.join("state.json")).expect("state.json"))
                .expect("JSON");
        assert!(state.get("part_changes").is_none());
        assert_eq!(state["part_diffs"].as_array().map(Vec::len), Some(1));
        assert_eq!(state["part_diffs_done"].as_array().map(Vec::len), Some(1));
        for sha in [&change_idx_sha, &before_sha, &added_sha] {
            assert_eq!(state["static_files"][format!("files/{sha}")], sha.as_str());
        }
    }
}
