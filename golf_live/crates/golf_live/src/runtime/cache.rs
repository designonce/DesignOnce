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

use super::NPM_FILES;
use super::Runtime;
use super::RuntimeError;

const DEFAULT_NPM_REGISTRY: &str = "https://registry.npmjs.org";

#[derive(Deserialize)]
struct Manifest {
    version: String,
    sha256: BTreeMap<String, String>,
}

fn npm_registry() -> String {
    std::env::var("NPM_CONFIG_REGISTRY")
        .or_else(|_| std::env::var("npm_config_registry"))
        .ok()
        .map(|value| value.trim().trim_end_matches('/').to_owned())
        .filter(|value| !value.is_empty())
        .unwrap_or_else(|| DEFAULT_NPM_REGISTRY.to_owned())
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
    let registry = npm_registry();
    manifest.populate(&assets, &cache, &registry, |package, url, out| {
        fetch_archive(package, &manifest.version, url, out)
    })?;
    Ok(cache)
}

impl Manifest {
    fn populate(
        &self,
        assets: &Path,
        cache: &Path,
        registry: &str,
        mut fetch: impl FnMut(&str, &str, &Path) -> io::Result<()>,
    ) -> Result<(), RuntimeError> {
        let parent = cache.parent().expect("version under runtime cache");
        fs::create_dir_all(parent)?;
        let lock = fs::File::options()
            .create(true)
            .truncate(false)
            .write(true)
            .open(parent.join(format!("{}.lock", self.version)))?;
        lock.lock()?;
        let mut complete = true;
        for (name, hash) in &self.sha256 {
            let path = cache.join(name);
            if path.try_exists()? {
                verify(&path, hash, cache, &path.display().to_string())?;
            } else {
                complete = false;
            }
        }
        if complete {
            copy_page_files(assets, cache)?;
            return Ok(());
        }

        // A previous release could leave a partially populated folder. Replace it only
        // after both archives and the wheel's page files have been checked and staged.
        let stage = tempfile::tempdir_in(parent)?;
        for package in ["cinema-js", "golf-js"] {
            let url = format!(
                "{registry}/@design-once/{package}/-/{package}-{}.tgz",
                self.version
            );
            let archive = tempfile::NamedTempFile::new_in(parent)?;
            fetch(package, &url, archive.path()).map_err(|error| RuntimeError::Download {
                url: url.clone(),
                cache: cache.to_owned(),
                detail: error.to_string(),
            })?;
            self.extract(package, &url, cache, stage.path(), archive.reopen()?)?;
        }
        copy_page_files(assets, stage.path())?;
        let old = tempfile::tempdir_in(parent)?;
        let previous = old.path().join("incomplete");
        if cache.try_exists()? {
            fs::rename(cache, &previous)?;
        }
        if let Err(error) = fs::rename(stage.path(), cache) {
            if previous.exists() {
                fs::rename(previous, cache)?;
            }
            return Err(error.into());
        }
        let _ = stage.keep();
        Ok(())
    }

    fn extract(
        &self,
        package: &str,
        url: &str,
        cache: &Path,
        out: &Path,
        input: fs::File,
    ) -> Result<(), RuntimeError> {
        let mut expected = self
            .sha256
            .iter()
            .filter(|(name, _)| {
                name.starts_with("LICENSE-golf-")
                    || (package == "cinema-js")
                        == matches!(
                            name.as_str(),
                            "cinema.js" | "worker.js" | "LICENSE-three.txt"
                        )
            })
            .collect::<BTreeMap<_, _>>();
        let mut decoded = flate2::read::GzDecoder::new(input).take(MAX_RUNTIME_BYTES + 1);
        let mut seen = std::collections::BTreeSet::new();
        // Never extract paths from the archive. Permit only ordinary files in package/.
        for item in tar::Archive::new(&mut decoded).entries()? {
            let mut entry = item?;
            let path = entry.path_bytes();
            let kind = entry.header().entry_type();
            if kind.is_pax_global_extensions()
                || (kind.is_dir() && matches!(path.as_ref(), b"package" | b"package/"))
            {
                continue;
            }
            let name = std::str::from_utf8(&path)
                .ok()
                .and_then(|s| s.strip_prefix("package/"))
                .filter(|name| {
                    !matches!(*name, "" | "." | "..") && !name.contains(['/', '\\', '\0'])
                })
                .ok_or_else(|| io::Error::other("invalid npm archive path"))?
                .to_owned();
            if !entry.header().entry_type().is_file()
                || seen.len() >= 64
                || !seen.insert(name.clone())
            {
                return Err(io::Error::other("invalid or duplicate npm archive member").into());
            }
            let Some(hash) = expected.remove(&name) else {
                // npm releases may include more declarations or other package metadata.
                continue;
            };
            let path = out.join(name);
            let mut file = fs::File::create(&path)?;
            if io::copy(&mut entry, &mut file)? != entry.size() {
                return Err(io::Error::other("truncated npm runtime file").into());
            }
            drop(file);
            verify(&path, hash, cache, url)?;
        }
        // Read the gzip trailer as well: the tar reader stops at the first zero block.
        io::copy(&mut decoded, &mut io::sink())?;
        if decoded.limit() == 0 || !expected.is_empty() {
            return Err(
                io::Error::other(format!("oversized or incomplete {package} archive")).into(),
            );
        }
        Ok(())
    }
}

fn verify(path: &Path, expected: &str, cache: &Path, url: &str) -> Result<(), RuntimeError> {
    let mut reader = fs::File::open(path)?.take(MAX_RUNTIME_BYTES + 1);
    let mut hash = sha2::Sha256::new();
    io::copy(&mut reader, &mut hash)?;
    let actual = format!("{:x}", hash.finalize());
    if reader.limit() == 0 || actual != expected {
        return Err(RuntimeError::Hash {
            url: url.to_owned(),
            cache: cache.to_owned(),
            expected: expected.to_owned(),
            actual,
        });
    }
    Ok(())
}

const MAX_REDIRECTS: &str = "3";
const CONNECT_TIMEOUT_SECONDS: &str = "10";
const TRANSFER_TIMEOUT_SECONDS: &str = "120";
const MAX_RUNTIME_BYTES: u64 = 128 * 1024 * 1024;

fn fetch_archive(package: &str, version: &str, url: &str, out: &Path) -> io::Result<()> {
    fetch_with_fallback(
        || download(url, out),
        || download_with_npm_pack(package, version, out),
    )
}

fn fetch_with_fallback(
    primary: impl FnOnce() -> io::Result<()>,
    fallback: impl FnOnce() -> io::Result<()>,
) -> io::Result<()> {
    let primary_error = match primary() {
        Ok(()) => return Ok(()),
        Err(error) => error,
    };
    match fallback() {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Err(primary_error),
        Err(fallback_error) => Err(io::Error::other(format!(
            "{primary_error}; npm pack fallback failed: {fallback_error}"
        ))),
    }
}

fn download_with_npm_pack(package: &str, version: &str, out: &Path) -> io::Result<()> {
    let parent = out.parent().unwrap_or_else(|| Path::new("."));
    let staging = tempfile::tempdir_in(parent)?;
    let spec = format!("@design-once/{package}@{version}");
    let output = Command::new(if cfg!(windows) { "npm.cmd" } else { "npm" })
        .current_dir(staging.path())
        .args(["pack", "--ignore-scripts", &spec])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output()?;
    if !output.status.success() {
        return Err(io::Error::other(
            String::from_utf8_lossy(&output.stderr).trim().to_owned(),
        ));
    }
    let archives = fs::read_dir(staging.path())?
        .collect::<io::Result<Vec<_>>>()?
        .into_iter()
        .filter(|entry| {
            entry.file_type().is_ok_and(|kind| kind.is_file())
                && entry.path().extension().is_some_and(|ext| ext == "tgz")
        })
        .collect::<Vec<_>>();
    let packed = match archives.as_slice() {
        [entry] => entry.path(),
        _ => {
            return Err(io::Error::other(format!(
                "npm pack produced {} archives for {spec}",
                archives.len()
            )));
        }
    };
    let copied = copy_download(
        fs::File::open(packed)?,
        fs::File::create(out)?,
        MAX_RUNTIME_BYTES,
    )?;
    if copied > MAX_RUNTIME_BYTES {
        return Err(io::Error::other("runtime download exceeds 128 MiB"));
    }
    Ok(())
}

fn download(url: &str, out: &Path) -> io::Result<()> {
    download_with_limit(url, out, MAX_RUNTIME_BYTES)
}

fn download_with_limit(url: &str, out: &Path, limit: u64) -> io::Result<()> {
    let file = fs::File::create(out)?;
    let mut child = Command::new(if cfg!(windows) { "curl.exe" } else { "curl" })
        .args([
            "--disable",
            "--fail",
            "--silent",
            "--show-error",
            "--location",
            "--proto",
            "=https",
            "--proto-redir",
            "=https",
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
    let copied = copy_download(child.stdout.take().expect("piped curl stdout"), file, limit);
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

fn copy_download(input: impl Read, mut output: impl Write, limit: u64) -> io::Result<u64> {
    io::copy(&mut input.take(limit + 1), &mut output)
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
    fn a_download_stops_after_the_first_excess_byte_and_refuses_local_urls() {
        let mut output = Vec::new();
        assert_eq!(
            copy_download(&b"more than five bytes"[..], &mut output, 5).expect("read"),
            6
        );
        assert_eq!(output, b"more t");
        let dir = tempfile::tempdir().expect("fixture");
        let source = dir.path().join("source");
        fs::write(&source, b"private").expect("source");
        let url = url::Url::from_file_path(source).expect("file URL");
        let out = dir.path().join("output");
        assert!(download(url.as_str(), &out).is_err());
        assert_eq!(fs::metadata(out).expect("output").len(), 0);
    }

    fn manifest() -> Manifest {
        Manifest {
            version: "1.2.3".into(),
            sha256: NPM_FILES
                .into_iter()
                .map(|file| {
                    (
                        file.to_owned(),
                        format!("{:x}", sha2::Sha256::digest(file.as_bytes())),
                    )
                })
                .collect(),
        }
    }

    fn archive(out: &Path, files: &[&str]) -> io::Result<()> {
        let mut tar = tar::Builder::new(flate2::write::GzEncoder::new(
            fs::File::create(out)?,
            flate2::Compression::fast(),
        ));
        let mut folder = tar::Header::new_gnu();
        folder.set_entry_type(tar::EntryType::Directory);
        folder.set_mode(0o755);
        folder.set_size(0);
        tar.append_data(&mut folder, "package/", io::empty())?;
        tar.append_pax_extensions([("comment", b"release".as_slice())])?;
        for file in files {
            let mut header = tar::Header::new_gnu();
            header.set_size(file.len() as u64);
            header.set_mode(0o644);
            tar.append_data(&mut header, format!("package/{file}"), file.as_bytes())?;
        }
        tar.into_inner()?.finish()?;
        Ok(())
    }

    fn fetch(_package: &str, url: &str, out: &Path) -> io::Result<()> {
        let files: &[&str] = match url.strip_prefix("https://registry.npmjs.org/@design-once/") {
            Some("cinema-js/-/cinema-js-1.2.3.tgz") => {
                &["cinema.js", "worker.js", "LICENSE-three.txt", "cinema.d.ts"]
            }
            Some("golf-js/-/golf-js-1.2.3.tgz") => &[
                "golf_js.js",
                "golf_js_bg.wasm",
                "golf_js_wasm.js",
                "golf_js.d.ts",
                "THIRD_PARTY_LICENSES.txt",
            ],
            _ => panic!("unexpected source {url}"),
        };
        archive(
            out,
            &[
                files,
                &[
                    "LICENSE-golf-MIT.txt",
                    "LICENSE-golf-APACHE.txt",
                    "package.json",
                    "README.md",
                ],
            ]
            .concat(),
        )
    }

    #[test]
    fn two_concurrent_readers_fetch_two_packages_then_work_offline() {
        let dir = tempfile::tempdir().expect("cache fixture");
        let assets = dir.path().join("source");
        crate::runtime::test_assets(&assets);
        let cache = dir.path().join("1.2.3");
        let calls = std::sync::atomic::AtomicUsize::new(0);
        let order = std::sync::atomic::Ordering::Relaxed;
        std::thread::scope(|s| {
            for _ in 0..2 {
                s.spawn(|| {
                    manifest()
                        .populate(
                            &assets,
                            &cache,
                            DEFAULT_NPM_REGISTRY,
                            |package, url, out| {
                                calls.fetch_add(1, order);
                                fetch(package, url, out)
                            },
                        )
                        .expect("reader");
                    assert_eq!(fs::read(cache.join("stage.js")).expect("page"), b"stage.js");
                });
            }
        });
        assert_eq!(calls.load(order), 2);
        manifest()
            .populate(&assets, &cache, DEFAULT_NPM_REGISTRY, |_, _, _| {
                panic!("offline")
            })
            .expect("warm");
        assert!(!cache.join("package.json").exists());
        assert!(!cache.join("cinema.d.ts").exists());
        fs::write(cache.join("cinema.js"), "corrupt").expect("corrupt");
        assert!(matches!(
            manifest().populate(&assets, &cache, DEFAULT_NPM_REGISTRY, |_, _, _| {
                panic!("offline")
            }),
            Err(RuntimeError::Hash { .. })
        ));
    }

    #[test]
    fn bad_archives_never_publish_partial_results() {
        let dir = tempfile::tempdir().expect("cache fixture");
        let source = dir.path().join("source");
        crate::runtime::test_assets(&source);
        let cache = dir.path().join("1.2.3");
        for files in [
            vec!["cinema.js", "cinema.js"],
            vec!["a/b"],
            vec!["worker.js"],
        ] {
            assert!(
                manifest()
                    .populate(&source, &cache, DEFAULT_NPM_REGISTRY, |_, _, out| {
                        archive(out, &files)
                    })
                    .is_err()
            );
            assert!(!cache.exists());
        }
        let mut bad = manifest();
        bad.sha256.insert("golf_js.js".into(), "0".repeat(64));
        assert!(matches!(
            bad.populate(&source, &cache, DEFAULT_NPM_REGISTRY, fetch),
            Err(RuntimeError::Hash { .. })
        ));
        assert!(!cache.exists());
        let failure = manifest()
            .populate(&source, &cache, DEFAULT_NPM_REGISTRY, |_, _, _| {
                Err(io::Error::other("offline"))
            })
            .expect_err("network");
        assert!(failure.to_string().contains("registry.npmjs.org"));
        assert!(!cache.exists());
        manifest()
            .populate(&source, &cache, DEFAULT_NPM_REGISTRY, fetch)
            .expect("retry");
    }

    #[test]
    fn custom_registry_and_npm_pack_fallback_work() {
        let dir = tempfile::tempdir().expect("cache fixture");
        let source = dir.path().join("source");
        crate::runtime::test_assets(&source);
        let cache = dir.path().join("1.2.3");
        let mut seen_urls = Vec::new();
        manifest()
            .populate(
                &source,
                &cache,
                "https://mirror.example.test/npm",
                |package, url, out| {
                    seen_urls.push(url.to_owned());
                    let default_url =
                        url.replace("https://mirror.example.test/npm", DEFAULT_NPM_REGISTRY);
                    fetch(package, &default_url, out)
                },
            )
            .expect("custom registry populates cache");
        assert_eq!(
            seen_urls,
            vec![
                "https://mirror.example.test/npm/@design-once/cinema-js/-/cinema-js-1.2.3.tgz",
                "https://mirror.example.test/npm/@design-once/golf-js/-/golf-js-1.2.3.tgz",
            ]
        );

        fetch_with_fallback(|| Err(io::Error::other("curl blocked")), || Ok(()))
            .expect("fallback succeeds");
        let missing_npm = fetch_with_fallback(
            || Err(io::Error::other("curl blocked")),
            || Err(io::Error::new(io::ErrorKind::NotFound, "npm not found")),
        )
        .expect_err("primary error preserved when npm missing");
        assert_eq!(missing_npm.to_string(), "curl blocked");
        let both_failed = fetch_with_fallback(
            || Err(io::Error::other("curl blocked")),
            || Err(io::Error::other("E403")),
        )
        .expect_err("both errors reported");
        assert_eq!(
            both_failed.to_string(),
            "curl blocked; npm pack fallback failed: E403"
        );
    }
}
