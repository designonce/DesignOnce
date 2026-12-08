/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! The contract in CONTRACT.md.

use std::fs;
use std::path::PathBuf;

/// The folders of the corpus directory, by name.
fn source_folders() -> Vec<(String, PathBuf)> {
    let mut folders = fs::read_dir(golf_test_data::data_dir())
        .expect("the corpus folder can be read")
        .map(|entry| {
            let entry = entry.expect("the corpus folder can be listed");
            let name = entry
                .file_name()
                .into_string()
                .expect("corpus folder names are UTF-8");
            assert!(
                entry.path().is_dir(),
                "{name} is directly in the corpus folder, not in a source's folder"
            );
            (name, entry.path())
        })
        .collect::<Vec<_>>();
    folders.sort();
    folders
}

fn is_licence(name: &str) -> bool {
    name == "LICENCE.md" || name.starts_with("LICENSE-")
}

#[test]
fn every_source_folder_has_a_licence() {
    let folders = source_folders();
    assert!(!folders.is_empty(), "the corpus has no source folders");
    let missing = folders
        .iter()
        .filter(|(_, path)| !path.join("LICENCE.md").is_file())
        .map(|(name, _)| name.as_str())
        .collect::<Vec<_>>();
    assert_eq!(missing, Vec::<&str>::new(), "folders without a LICENCE.md");
}

#[test]
fn every_file_in_the_corpus_has_one_static_in_all() {
    let mut files = source_folders()
        .into_iter()
        .flat_map(|(folder, path)| {
            fs::read_dir(&path)
                .unwrap_or_else(|e| panic!("reading {}: {e}", path.display()))
                .map(move |entry| {
                    let name = entry
                        .expect("a source folder can be listed")
                        .file_name()
                        .into_string()
                        .expect("corpus file names are UTF-8");
                    (folder.clone(), name)
                })
        })
        .filter(|(_, name)| !is_licence(name))
        .map(|(folder, name)| format!("{folder}/{name}"))
        .collect::<Vec<_>>();
    files.sort();
    let mut listed = golf_test_data::ALL
        .iter()
        .map(|data| data.file.to_owned())
        .collect::<Vec<_>>();
    listed.sort();
    assert_eq!(listed, files);
}
