/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use std::collections::BTreeMap;
use std::fs;
use std::io;
use std::io::Read;
use std::io::Write;
use std::path::Path;
use std::path::PathBuf;
use std::process::Command;
use std::process::Stdio;

use serde::Deserialize;
use sha2::Digest;

use super::CDN;
use super::NPM_FILES;
use super::Runtime;
use super::RuntimeError;

#[derive(Deserialize)]
struct Manifest {
    version: String,
    sha256: BTreeMap<String, String>,
}

pub(crate) fn local_assets() -> Result<PathBuf, RuntimeError> {
    if let Some(folder) = std::env::var_os("GOLF_LIVE_ASSETS") {
        let folder = PathBuf::from(folder);
        if !folder.join("cinema.js").is_file() {
            return Err(io::Error::other(format!(
                "GOLF_LIVE_ASSETS is missing cinema.js: {}",
                folder.display()
            ))
            .into());
        }
        return Ok(folder.canonicalize()?);
    }
    let assets = crate::live::page_assets()?;
    let Runtime::Npm { version, .. } = Runtime::installed()? else {
        if !assets.join("cinema.js").is_file() {
            return Err(io::Error::other(
                "Cinema JS runtime is missing; set GOLF_LIVE_ASSETS to its folder",
            )
            .into());
        }
        return Ok(assets.canonicalize()?);
    };
    let manifest_path = assets.join("runtime.json");
    let manifest: Manifest = serde_json::from_slice(&fs::read(&manifest_path)?)?;
    if manifest.version != version
        || manifest.sha256.len() != NPM_FILES.len()
        || !NPM_FILES.iter().all(|name| {
            manifest.sha256.get(*name).is_some_and(|hash| {
                hash.len() == 64
                    && hash
                        .bytes()
                        .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
            })
        })
    {
        return Err(RuntimeError::Manifest(manifest_path));
    }
    let base = if cfg!(windows) {
        std::env::var_os("LOCALAPPDATA").map(PathBuf::from)
    } else {
        std::env::var_os("XDG_CACHE_HOME")
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".cache")))
    }
    .ok_or_else(|| {
        io::Error::other("Cannot find the user runtime cache directory; set GOLF_LIVE_ASSETS")
    })?;
    let cache = base.join("design-once/runtime").join(version);
    manifest.populate(&cache, download)?;
    copy_page_files(&assets, &cache)?;
    Ok(cache)
}

impl Manifest {
    fn populate(
        &self,
        cache: &Path,
        fetch: impl Fn(&str, &Path) -> io::Result<()>,
    ) -> Result<(), RuntimeError> {
        fs::create_dir_all(cache)?;
        for (name, expected) in &self.sha256 {
            let package = if matches!(
                name.as_str(),
                "cinema.js" | "worker.js" | "LICENSE-three.txt"
            ) {
                "cinema-js"
            } else {
                "golf-js"
            };
            let url = format!("{CDN}/@design-once/{package}@{}/{name}", self.version);
            let path = cache.join(name);
            let verify = |path: &Path| -> Result<(), RuntimeError> {
                let actual = format!("{:x}", sha2::Sha256::digest(fs::read(path)?));
                if actual != *expected {
                    return Err(RuntimeError::Hash {
                        url: url.clone(),
                        cache: cache.to_owned(),
                        expected: expected.clone(),
                        actual,
                    });
                }
                Ok(())
            };
            if path.try_exists()? {
                verify(&path)?;
                continue;
            }
            let temporary = tempfile::NamedTempFile::new_in(cache)?;
            fetch(&url, temporary.path()).map_err(|error| RuntimeError::Download {
                url: url.clone(),
                cache: cache.to_owned(),
                detail: error.to_string(),
            })?;
            verify(temporary.path())?;
            match temporary.persist_noclobber(&path) {
                Ok(_) => {}
                Err(error) if error.error.kind() == io::ErrorKind::AlreadyExists => verify(&path)?,
                Err(error) => return Err(error.error.into()),
            }
        }
        Ok(())
    }
}

const MAX_REDIRECTS: &str = "3";
const CONNECT_TIMEOUT_SECONDS: &str = "10";
const TRANSFER_TIMEOUT_SECONDS: &str = "120";
const MAX_RUNTIME_BYTES: u64 = 128 * 1024 * 1024;

fn download(url: &str, out: &Path) -> io::Result<()> {
    download_with_limit(url, out, MAX_RUNTIME_BYTES)
}

fn download_with_limit(url: &str, out: &Path, limit: u64) -> io::Result<()> {
    let mut child = Command::new(if cfg!(windows) { "curl.exe" } else { "curl" })
        .args([
            "--disable",
            "--fail",
            "--silent",
            "--show-error",
            "--location",
            "--max-redirs",
            MAX_REDIRECTS,
            "--connect-timeout",
            CONNECT_TIMEOUT_SECONDS,
            "--max-time",
            TRANSFER_TIMEOUT_SECONDS,
        ])
        .arg(url)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    let mut file = fs::File::create(out)?;
    let copied = io::copy(
        &mut child
            .stdout
            .take()
            .expect("piped curl stdout")
            .take(limit + 1),
        &mut file,
    );
    if copied.as_ref().is_ok_and(|bytes| *bytes > limit) || copied.is_err() {
        let _ = child.kill();
    }
    let output = child.wait_with_output()?;
    if copied? > limit {
        return Err(io::Error::other("runtime download exceeds 128 MiB"));
    }
    if !output.status.success() {
        return Err(io::Error::other(
            String::from_utf8_lossy(&output.stderr).into_owned(),
        ));
    }
    Ok(())
}

fn copy_page_files(source: &Path, out: &Path) -> io::Result<()> {
    fs::create_dir_all(out)?;
    for entry in fs::read_dir(source)? {
        let entry = entry?;
        let name = entry.file_name();
        if name
            .to_str()
            .is_some_and(|name| NPM_FILES.contains(&name) || name == "runtime.json")
        {
            continue;
        }
        let target = out.join(&name);
        if entry.file_type()?.is_dir() {
            copy_page_files(&entry.path(), &target)?;
        } else {
            let bytes = fs::read(entry.path())?;
            if fs::read(&target).ok().as_ref() != Some(&bytes) {
                let mut temp = tempfile::NamedTempFile::new_in(out)?;
                temp.write_all(&bytes)?;
                temp.persist(target).map_err(|error| error.error)?;
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cache_downloads_verified_files_once_and_serves_local_pages_offline() {
        let dir = tempfile::tempdir().expect("cache fixture");
        let source = dir.path().join("source");
        crate::runtime::test_assets(&source);
        let manifest = Manifest {
            version: "1.2.3".into(),
            sha256: NPM_FILES
                .into_iter()
                .map(|name| {
                    (
                        name.to_owned(),
                        format!(
                            "{:x}",
                            sha2::Sha256::digest(fs::read(source.join(name)).expect("fixture"))
                        ),
                    )
                })
                .collect(),
        };
        let cache = dir.path().join("cache/1.2.3");
        let fetched = std::cell::RefCell::new(Vec::new());
        manifest
            .populate(&cache, |url, out| {
                fetched.borrow_mut().push(url.to_owned());
                let name = url.rsplit('/').next().expect("file URL");
                let local =
                    url::Url::from_file_path(source.join(name)).expect("absolute fixture URL");
                download(local.as_str(), out)
            })
            .expect("populate verified runtime");
        assert_eq!(fetched.borrow().len(), NPM_FILES.len());
        assert!(
            fetched
                .borrow()
                .contains(&format!("{CDN}/@design-once/golf-js@1.2.3/golf_js_wasm.js"))
        );
        copy_page_files(&source, &cache).expect("local page assets");
        manifest
            .populate(&cache, |_, _| panic!("verified cache must not download"))
            .expect("offline reuse");
        assert_eq!(
            fs::read(cache.join("stage.js")).expect("stage"),
            b"stage.js"
        );
        assert_eq!(
            fs::read(cache.join("cinema.js")).expect("real Cinema"),
            b"cinema.js"
        );
        fs::write(cache.join("cinema.js"), "corrupt").expect("corrupt cache");
        assert!(matches!(
            manifest.populate(&cache, |_, _| panic!("corrupt cache must be refused")),
            Err(RuntimeError::Hash { .. })
        ));
    }

    #[test]
    fn download_stops_at_the_byte_limit() {
        let dir = tempfile::tempdir().expect("fixture");
        let source = dir.path().join("source");
        fs::write(&source, b"more than five bytes").expect("source");
        let url = url::Url::from_file_path(&source).expect("file URL");
        let out = dir.path().join("output");
        assert!(download_with_limit(url.as_str(), &out, 5).is_err());
        assert!(fs::metadata(out).expect("output").len() <= 6);
    }

    #[test]
    fn interrupted_downloads_and_mismatches_never_publish_unverified_bytes() {
        let dir = tempfile::tempdir().expect("download fixture");
        let manifest = Manifest {
            version: "1.2.3".into(),
            sha256: BTreeMap::from([(
                "cinema.js".into(),
                format!("{:x}", sha2::Sha256::digest(b"correct")),
            )]),
        };
        let cache = dir.path().join("1.2.3");
        let error = manifest
            .populate(&cache, |_, _| Err(io::Error::other("offline")))
            .expect_err("no network");
        assert!(
            error
                .to_string()
                .contains("https://cdn.jsdelivr.net/npm/@design-once/cinema-js@1.2.3/cinema.js")
        );
        assert!(error.to_string().contains(&cache.display().to_string()));
        assert!(matches!(
            manifest.populate(&cache, |_, out| fs::write(out, "wrong")),
            Err(RuntimeError::Hash { .. })
        ));
        assert!(!cache.join("cinema.js").exists());
        manifest
            .populate(&cache, |_, out| fs::write(out, "correct"))
            .expect("retry successful");
        assert_eq!(
            fs::read(cache.join("cinema.js")).expect("verified file"),
            b"correct"
        );
    }
}
