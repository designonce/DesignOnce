/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use std::fs;
use std::io;
use std::path::Path;
use std::path::PathBuf;

use sha2::Digest;
use sha2::Sha256;

use super::http::confined;

#[derive(Default)]
pub(super) struct Assets {
    folder: Option<PathBuf>,
}

impl Assets {
    pub(super) fn new(folder: &Path) -> io::Result<Self> {
        let folder = folder.canonicalize()?;
        fs::read(confined(&folder, "live.html")?)?;
        Ok(Self {
            folder: Some(folder),
        })
    }

    pub(super) fn file(&self, bundled: &Path, name: &str) -> io::Result<PathBuf> {
        if let Some(folder) = &self.folder
            && (super::PAGE_FILES.contains(&name)
                || ["live.html", "stage.html", "stage.js", "golf-feed.js"].contains(&name))
        {
            match confined(folder, name) {
                Ok(file) => return Ok(file),
                Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                Err(error) => return Err(error),
            }
        }
        confined(bundled, name)
    }

    pub(super) fn revision(&self, bundled: &Path) -> io::Result<String> {
        let mut hash = Sha256::new();
        ["live.html", "stage.html", "stage.js", "golf-feed.js"]
            .into_iter()
            .chain(super::PAGE_FILES)
            .try_for_each(|name| -> io::Result<()> {
                let bytes = fs::read(self.file(bundled, name)?)?;
                hash.update((bytes.len() as u64).to_le_bytes());
                hash.update(bytes);
                Ok(())
            })?;
        Ok(format!("{:x}", hash.finalize()))
    }
}

/// Find a public file under the project's authored pages, including nested entries.
pub(super) fn authored(root: &Path, name: &str) -> io::Result<Option<PathBuf>> {
    if name.split('/').any(|part| part.starts_with('.')) {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "private page path",
        ));
    }
    let pages = match confined(root, "pages") {
        Ok(folder) => folder,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error),
    };
    match confined(&pages, name) {
        Ok(file) if file.is_file() => {
            crate::page::authored::check_public_file(&file)?;
            for ancestor in file
                .ancestors()
                .skip(1)
                .take_while(|path| path.starts_with(&pages))
            {
                crate::page::authored::check_public_folder(ancestor)?;
            }
            Ok(Some(file))
        }
        Ok(_) => Ok(None),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    }
}

pub(super) fn revision(root: &Path, bundled: &Path, assets: &Assets) -> io::Result<String> {
    let runtime = assets.revision(bundled)?;
    let pages = match confined(root, "pages") {
        Ok(folder) => folder,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(runtime),
        Err(error) => return Err(error),
    };
    let mut files = Vec::new();
    let mut folders = vec![pages.clone()];
    while let Some(folder) = folders.pop() {
        for entry in fs::read_dir(folder)? {
            let entry = entry?;
            if entry.file_name().to_string_lossy().starts_with('.') {
                continue;
            }
            let kind = entry.file_type()?;
            if kind.is_dir() {
                folders.push(entry.path());
            } else if kind.is_file() {
                files.push(entry.path());
            }
        }
    }
    files.sort();
    let mut hash = Sha256::new();
    hash.update(runtime);
    for path in files {
        let metadata = fs::metadata(&path)?;
        let relative = path.strip_prefix(&pages).map_err(io::Error::other)?;
        hash.update(relative.as_os_str().as_encoded_bytes());
        hash.update(metadata.len().to_le_bytes());
        let modified = metadata
            .modified()?
            .duration_since(std::time::UNIX_EPOCH)
            .map_err(io::Error::other)?;
        hash.update(modified.as_nanos().to_le_bytes());
    }
    Ok(format!("{:x}", hash.finalize()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn authored_pages_keep_saved_model_and_report_payloads_private() {
        let root = tempfile::tempdir().expect("project");
        let pages = root.path().join("pages");
        for storage in ["payloads", "generations"] {
            let folder = pages.join("accidental").join(storage);
            fs::create_dir_all(&folder).expect("copied output");
            fs::write(folder.parent().expect("output").join(".lock"), "").expect("lock");
            fs::write(folder.join("secret"), b"private data").expect("private file");
            let path = format!("accidental/{storage}/secret");
            assert_eq!(
                authored(root.path(), &path)
                    .expect_err("local route refused")
                    .kind(),
                io::ErrorKind::PermissionDenied
            );
            let mut files = std::collections::BTreeMap::new();
            assert_eq!(
                crate::page::authored::page_files(&pages, &pages, &mut files)
                    .expect_err("publisher refused")
                    .kind(),
                io::ErrorKind::PermissionDenied
            );
            assert!(files.is_empty());
        }
    }

    #[test]
    fn detached_model_manifest_is_private() {
        use crate::model_artifacts::fixture;

        let project = tempfile::tempdir().expect("project");
        let pages = project.path().join("pages");
        let source = project.path().join("build/stand");
        fixture::save(&source, &fixture::box_group("stand"), b"private data");
        fs::create_dir(&pages).expect("pages");
        fs::copy(source.join("manifest.json"), pages.join("manifest.json"))
            .expect("detached private manifest");

        assert_eq!(
            authored(project.path(), "manifest.json")
                .expect_err("private manifest download")
                .kind(),
            io::ErrorKind::PermissionDenied,
        );
        let mut files = std::collections::BTreeMap::new();
        assert_eq!(
            crate::page::authored::page_files(&pages, &pages, &mut files)
                .expect_err("private manifest publication")
                .kind(),
            io::ErrorKind::PermissionDenied,
        );
        assert!(files.is_empty());
    }

    #[test]
    fn a_web_manifest_allows_public_assets_and_a_detached_golf_pickle_is_private() {
        let project = tempfile::tempdir().expect("project");
        let pages = project.path().join("pages");
        let payloads = pages.join("payloads");
        fs::create_dir_all(&payloads).expect("web assets");
        fs::write(pages.join("manifest.json"), r#"{"name":"Stand review"}"#).expect("web manifest");
        fs::write(payloads.join("measurement.json"), "[42]").expect("public data");
        let mut files = std::collections::BTreeMap::new();
        crate::page::authored::page_files(&pages, &pages, &mut files).expect("public page");
        assert!(files.contains_key("payloads/measurement.json"));
        assert!(
            authored(project.path(), "payloads/measurement.json")
                .expect("public data")
                .is_some()
        );
        let pickle = format!("payloads/{}.pickle", "a".repeat(64));
        fs::write(pages.join(&pickle), "private").expect("detached payload");
        assert_eq!(
            authored(project.path(), &pickle)
                .expect_err("private")
                .kind(),
            io::ErrorKind::PermissionDenied
        );
        assert_eq!(
            crate::page::authored::page_files(&pages, &pages, &mut files)
                .expect_err("private publication")
                .kind(),
            io::ErrorKind::PermissionDenied
        );
    }

    #[test]
    fn edits_and_removals_change_revision_with_bundled_fallback() {
        let source = tempfile::tempdir().expect("source folder");
        let bundled = tempfile::tempdir().expect("bundled folder");
        ["live.html", "stage.html", "stage.js", "golf-feed.js"]
            .into_iter()
            .chain(crate::live::PAGE_FILES)
            .for_each(|name| fs::write(bundled.path().join(name), name).expect("bundled asset"));
        let defaults = Assets::default();
        let original = defaults.revision(bundled.path()).expect("bundled revision");
        fs::write(bundled.path().join("live.css"), "edited CSS").expect("edit bundled CSS");
        assert_ne!(
            defaults
                .revision(bundled.path())
                .expect("updated bundled revision"),
            original
        );
        fs::write(source.path().join("live.html"), "<head></head>").expect("source page");
        let assets = Assets::new(source.path()).expect("development assets");
        let initial = assets.revision(bundled.path()).expect("initial revision");
        assert_eq!(
            assets.file(bundled.path(), "live.js").expect("fallback"),
            bundled.path().join("live.js")
        );
        fs::write(source.path().join("live.js"), "edited").expect("edit source");
        assert_eq!(
            assets.file(bundled.path(), "live.js").expect("override"),
            source.path().join("live.js")
        );
        assert_ne!(
            assets.revision(bundled.path()).expect("edited revision"),
            initial
        );
        fs::remove_file(source.path().join("live.js")).expect("remove override");
        assert_eq!(
            assets.revision(bundled.path()).expect("restored revision"),
            initial
        );
    }
}
