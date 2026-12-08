/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use std::io;
use std::io::Read;

use serde::Deserialize;
use serde::Serialize;

use super::generate_write_key;
use super::http;
use super::invalid;
use super::sha256_hex;
use crate::folder::Folder;
use crate::project::ChatgptSite;
use crate::project::Project;

pub(crate) const VERIFIER: &str = "codex_write_key_sha256";
const PRIVATE: &str = "golf-site-credentials";
const RECOVERY: &str = "Restore the matching workspace credential or supply an explicit write_key on hidden stdin. To deploy a new verifier, explicitly request rotate_write_key: true.";

#[derive(Serialize, Deserialize)]
struct Saved {
    project_id: String,
    origin: Option<String>,
    key: String,
}

fn write_private(folder: &Folder, name: &str, bytes: &[u8]) -> io::Result<()> {
    let temp = format!(".tmp-{}", http::random_hex(16));
    folder.write_temp(&temp, bytes)?;
    folder.rename(&temp, name)?;
    folder.sync()
}

fn load(folder: &Folder, name: &str) -> io::Result<Option<Saved>> {
    let stat = match folder.status(name) {
        Ok(stat) => stat,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error),
    };
    if !stat.regular || stat.symlink {
        return Err(invalid("Unsafe hosted Site credential file"));
    }
    let file = folder.open_read(name)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let meta = file.metadata()?;
        if meta.uid() != rustix::process::getuid().as_raw()
            || meta.mode() & 0o777 != 0o600
            || meta.nlink() != 1
        {
            return Err(invalid(
                "Hosted Site credential must be an owner-only file (0600)",
            ));
        }
    }
    const MAX_BYTES: u64 = 8192;
    let mut bytes = Vec::new();
    file.take(MAX_BYTES + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > MAX_BYTES {
        return Err(invalid("Oversized hosted Site credential"));
    }
    serde_json::from_slice(&bytes)
        .map(Some)
        .map_err(|_| invalid("Invalid hosted Site credential"))
}

pub(super) fn resolve(
    project: &Project,
    expected: &ChatgptSite,
    rotate: bool,
) -> io::Result<(String, &'static str)> {
    let state = std::env::var_os("XDG_STATE_HOME")
        .map(std::path::PathBuf::from)
        .filter(|path| path.is_absolute())
        .or_else(|| {
            std::env::var_os("HOME").map(|home| std::path::PathBuf::from(home).join(".local/state"))
        })
        .ok_or_else(|| {
            invalid("Set XDG_STATE_HOME to a private state directory outside the Site checkout.")
        })?;
    resolve_at(project, expected, rotate, &state)
}

fn resolve_at(
    project: &Project,
    expected: &ChatgptSite,
    rotate: bool,
    state: &std::path::Path,
) -> io::Result<(String, &'static str)> {
    if !cfg!(unix) {
        return Err(invalid(
            "Private hosted key storage needs Unix file permissions. Supply an explicit write_key on hidden stdin.",
        ));
    }
    let lock = project.lock()?;
    let mut record = project.read()?;
    let site = record
        .chatgpt_site
        .as_mut()
        .filter(|site| site.project_id == expected.project_id && site.url == expected.url)
        .ok_or_else(|| {
            invalid("The recorded Site changed during connection. Retry site-connect.")
        })?;
    let root = project.root.canonicalize()?;
    let checkout = root
        .ancestors()
        .find(|path| path.join(".git").exists())
        .unwrap_or(&root);
    std::fs::create_dir_all(state)?;
    let state = state.canonicalize()?;
    if state.starts_with(checkout) {
        return Err(invalid("Choose XDG_STATE_HOME outside the Site checkout."));
    }
    let dir = Folder::open(&state)?
        .create_child(PRIVATE)
        .map_err(|error| {
            invalid(format!(
                "Cannot open the private hosted key directory: {error}. {RECOVERY}"
            ))
        })?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let meta = std::fs::symlink_metadata(state.join(PRIVATE))?;
        if !meta.is_dir()
            || meta.uid() != rustix::process::getuid().as_raw()
            || meta.mode() & 0o077 != 0
        {
            return Err(invalid(format!(
                "Hosted credentials require a private user state directory (0700). {RECOVERY}"
            )));
        }
    }
    let existing = site.other.get(VERIFIER);
    let filename =
        |key_hash: &str| format!("{}-{}", sha256_hex(site.project_id.as_bytes()), key_hash);
    let old_name = existing
        .and_then(|v| v.as_str())
        .filter(|hash| hash.len() == 64 && hash.bytes().all(|b| b.is_ascii_hexdigit()))
        .map(filename);
    if !rotate {
        if let Some(name) = old_name.as_deref() {
            let mut saved = load(&dir, name)
                .map_err(|e| invalid(format!("Unreadable hosted write key: {e}. {RECOVERY}")))?
                .ok_or_else(|| {
                    invalid(format!(
                        "Missing local write key for this recorded Site. {RECOVERY}"
                    ))
                })?;
            if !valid_key(&saved.key)
                || saved.project_id != site.project_id
                || (saved.origin.is_some() && saved.origin != site.url)
                || existing.and_then(|v| v.as_str()) != Some(&sha256_hex(saved.key.as_bytes()))
            {
                return Err(invalid(format!(
                    "Hosted key does not match the recorded Site, origin or verifier. {RECOVERY}"
                )));
            }
            if saved.origin.is_none() && site.url.is_some() {
                saved.origin.clone_from(&site.url);
                write_private(&dir, name, &serde_json::to_vec(&saved)?)?;
            }
            return Ok((saved.key, "reused"));
        }
        if existing.is_some() || site.url.is_some() {
            return Err(invalid(format!(
                "Missing local write key for this recorded Site. {RECOVERY}"
            )));
        }
    }
    let saved = Saved {
        project_id: site.project_id.clone(),
        origin: site.url.clone(),
        key: generate_write_key()?,
    };
    let verifier = sha256_hex(saved.key.as_bytes());
    write_private(&dir, ".gitignore", b"*\n")?;
    write_private(&dir, &filename(&verifier), &serde_json::to_vec(&saved)?)?;
    site.other.insert(VERIFIER.into(), verifier.into());
    project.write_site(&lock, Some(site))?;
    if let Some(old) = old_name {
        match dir.remove(&old) {
            Ok(()) => dir.sync()?,
            Err(e) if e.kind() == io::ErrorKind::NotFound => (),
            Err(e) => return Err(e),
        }
    }
    Ok((saved.key, if rotate { "rotated" } else { "created" }))
}

fn valid_key(key: &str) -> bool {
    key.len() == 43
        && key
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
}

#[cfg(all(test, unix))]
mod tests {
    use std::fs;
    use std::os::unix::fs::PermissionsExt;

    use super::*;

    #[test]
    fn lost_damaged_and_mismatched_credentials_require_recovery() {
        let dir = tempfile::tempdir().expect("workspace");
        fs::create_dir(dir.path().join(".git")).expect("Site checkout");
        let project = Project::new(dir.path());
        let state = tempfile::tempdir().expect("private state");
        let resolve = |project: &Project, site: &ChatgptSite, rotate| {
            resolve_at(project, site, rotate, state.path())
        };
        let mut site = ChatgptSite {
            project_id: "first".into(),
            name: "first".into(),
            url: None,
            other: Default::default(),
        };
        let record =
            |site: &ChatgptSite| crate::site::record(&project, site.clone(), true).expect("record");
        record(&site);
        let (key, source) = resolve(&project, &site, false).expect("prepare");
        assert_eq!(source, "created");
        let verifier = sha256_hex(key.as_bytes());
        let file = state
            .path()
            .join(PRIVATE)
            .join(format!("{}-{verifier}", sha256_hex(b"first")));
        assert_eq!(
            fs::metadata(&file).expect("stat").permissions().mode() & 0o777,
            0o600
        );
        assert!(
            !fs::read_to_string(project.root.join(crate::project::SITE_MANIFEST))
                .expect("descriptor")
                .contains(&key)
        );
        site.url = Some("https://first.example".into());
        record(&site);
        assert_eq!(resolve(&project, &site, false).expect("bind").1, "reused");
        site.url = Some("https://different.example".into());
        record(&site);
        assert!(
            resolve(&project, &site, false)
                .map(|_| ())
                .expect_err("mismatch")
                .to_string()
                .contains("does not match")
        );
        site.url = Some("https://first.example".into());
        record(&site);
        fs::set_permissions(&file, fs::Permissions::from_mode(0o644)).expect("change mode");
        assert!(
            resolve(&project, &site, false)
                .map(|_| ())
                .expect_err("mode")
                .to_string()
                .contains("Unreadable")
        );
        fs::remove_file(file).expect("lost credential");
        let before =
            fs::read(project.root.join(crate::project::SITE_MANIFEST)).expect("descriptor");
        assert!(
            resolve(&project, &site, false)
                .map(|_| ())
                .expect_err("missing")
                .to_string()
                .contains("Missing")
        );
        assert_eq!(
            fs::read(project.root.join(crate::project::SITE_MANIFEST)).expect("unchanged"),
            before
        );
        let (replacement, source) = resolve(&project, &site, true).expect("explicit rotation");
        assert_eq!(source, "rotated");
        assert!(replacement != key);
        site.project_id = "other".into();
        site.url = None;
        record(&site);
        let (other, source) = resolve(&project, &site, false).expect("new Site");
        assert_eq!(source, "created");
        assert!(other != replacement);
    }
}
