/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Built-in Golf documentation and host page assets.

use std::fs;
use std::io;
use std::path::Path;
use std::path::PathBuf;

use golf_guidance::PLUGIN_FILES;
use golf_guidance::SECTIONS;
use golf_guidance::SKILLS;
use golf_live_protocol::ErrorKind;
use golf_live_protocol::ErrorReply;
use serde_json::Value;
use serde_json::json;

/// The plugin's skills and their files; no project setup or selected profile is needed.
fn plugin_skills() -> Vec<Value> {
    PLUGIN_FILES
        .iter()
        .filter(|file| file.path.ends_with("/SKILL.md"))
        .map(|entry| {
            let name = entry.path.trim_end_matches("/SKILL.md");
            let about = entry
                .text
                .lines()
                .find_map(|line| line.strip_prefix("description: "))
                .unwrap_or_default();
            json!({
                "section": name,
                "about": about,
                "files": PLUGIN_FILES.iter()
                    .filter(|file| file.path.starts_with(&format!("{name}/")))
                    .map(|file| file.path)
                    .collect::<Vec<_>>(),
            })
        })
        .collect()
}

/// A plugin skill or reference, a legacy topic alias, or the list of available topics.
pub fn docs(section: Option<&str>) -> Result<Value, ErrorReply> {
    match section {
        None => Ok(json!({
            "sections": SECTIONS
                .iter()
                .map(|section| json!({"section": section.name, "about": section.about}))
                .collect::<Vec<_>>(),
            "skills": plugin_skills(),
        })),
        Some(wanted) => find(wanted).map(|text| json!({"section": wanted, "text": text})),
    }
}

/// What `docs` gives, as markdown.
pub fn docs_text(section: Option<&str>) -> Result<String, ErrorReply> {
    match section {
        None => {
            let sections = SECTIONS.iter().fold(
                "# golf docs\n\n`golf docs <topic>` returns the plugin skill's SKILL.md, a plugin reference or session file by its path (for example `golf-cad/reference/api.md`), or a legacy topic alias. No setup is required; `--json` returns JSON.\n\nLegacy topics:\n\n"
                    .to_owned(),
                |text, section| text + &format!("- `{}`: {}\n", section.name, section.about),
            );
            Ok(plugin_skills().iter().fold(
                sections + "\nPlugin skills (use `golf docs <skill>` or `golf docs <skill>/<path>`):\n\n",
                |text, skill| text + &format!("- `{}`: {}\n", skill["section"].as_str().unwrap_or_default(), skill["about"].as_str().unwrap_or_default()),
            ))
        }
        Some(wanted) => find(wanted),
    }
}

/// Resolve legacy topic aliases and plugin paths.
fn find(wanted: &str) -> Result<String, ErrorReply> {
    if let Some(section) = SECTIONS.iter().find(|section| section.name == wanted) {
        return Ok(section.text.to_owned());
    }
    let path = if wanted.contains('/') {
        wanted.to_owned()
    } else {
        format!("{wanted}/SKILL.md")
    };
    if let Some(file) = PLUGIN_FILES.iter().find(|file| file.path == path) {
        return Ok(file.text.to_owned());
    }
    Err(ErrorReply::new(
        ErrorKind::NotFound,
        format!(
            "there is no section {wanted:?}; the sections are {:?}",
            SECTIONS.map(|s| s.name)
        ),
    ))
}

/// A path in the project as `init` reports it, with `/` between its parts.
fn shown(path: &Path) -> String {
    match path.as_os_str().is_empty() {
        true => ".".to_owned(),
        false => path.to_string_lossy().replace('\\', "/"),
    }
}

fn refuse_linked_archive(root: &Path) -> io::Result<()> {
    let archive = Path::new(".agents/retired-golf-skills/check");
    if through_link(root, archive) {
        return Err(io::Error::other(
            ".agents/retired-golf-skills is inside a linked folder",
        ));
    }
    Ok(())
}

/// A path in `.agents/retired-golf-skills/` that nothing is at, for `skill`'s folder or one of
/// its files: `<skill>[/<file>]`, or `<skill>-<n>[/<file>]`. Makes the folder it goes in.
fn free_archive(root: &Path, skill: &str, file: Option<&Path>) -> io::Result<PathBuf> {
    let base = Path::new(".agents/retired-golf-skills");
    let at = |folder: &str| file.map_or_else(|| base.join(folder), |f| base.join(folder).join(f));
    let mut number = 0;
    let mut archive = at(skill);
    loop {
        match fs::symlink_metadata(root.join(&archive)) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => break,
            Err(e) => return Err(e),
            Ok(_) => {
                number += 1;
                archive = at(&format!("{skill}-{number}"));
            }
        }
    }
    if through_link(root, &archive) {
        return Err(io::Error::other(format!(
            "{} is inside a linked folder",
            shown(&archive)
        )));
    }
    if let Some(parent) = archive.parent() {
        fs::create_dir_all(root.join(parent))?;
    }
    Ok(archive)
}

/// Whether a folder on the way to `path`, a path from `root`, is a link.
fn through_link(root: &Path, path: &Path) -> bool {
    path.ancestors()
        .skip(1)
        .any(|parent| fs::symlink_metadata(root.join(parent)).is_ok_and(|meta| meta.is_symlink()))
}

/// Write an asset without following project links or replacing edits without archiving them.
fn write_asset(
    root: &Path,
    relative: &Path,
    archive: &str,
    file: &Path,
    bytes: &[u8],
) -> io::Result<bool> {
    if through_link(root, relative) {
        return Err(io::Error::other(format!(
            "{} is inside a linked folder",
            shown(relative)
        )));
    }
    let at = root.join(relative);
    if let Some(parent) = at.parent() {
        fs::create_dir_all(parent)?;
    }
    match fs::symlink_metadata(&at) {
        Ok(meta) if meta.is_file() && fs::read(&at)? == bytes => return Ok(false),
        Ok(_) => {
            let retired = free_archive(root, archive, Some(file))?;
            fs::rename(&at, root.join(retired))?;
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
        Err(e) => return Err(e),
    }
    fs::write(&at, bytes)?;
    Ok(true)
}

/// Write missing page helpers or replace helpers from a different golf build.
pub fn ensure_pages(root: &Path) -> io::Result<Vec<String>> {
    refuse_linked_golf(root)?;
    let pages = root.join(".golf/pages");
    let record = match fs::read(pages.join(".golf-build.json")) {
        Ok(bytes) => serde_json::from_slice::<Value>(&bytes).ok(),
        Err(e) if e.kind() == io::ErrorKind::NotFound => None,
        Err(e) => return Err(e),
    };
    let current = record.as_ref().is_some_and(|record| {
        record["golf"] == env!("CARGO_PKG_VERSION")
            && record["build"] == json!(crate::build_id::own())
    });
    let complete = SKILLS
        .iter()
        .filter(|skill| skill.name == "golf-examples")
        .flat_map(|skill| skill.files)
        .filter(|file| !file.path.ends_with(".md"))
        .all(|file| pages.join(file.path).is_file());
    if current && complete {
        return Ok(Vec::new());
    }
    write_pages(root)
}

/// Page helpers and starters from the installed golf build, not the plugin markdown.
pub fn write_pages(root: &Path) -> io::Result<Vec<String>> {
    refuse_linked_golf(root)?;
    refuse_linked_archive(root)?;
    let mut written = Vec::new();
    for file in SKILLS
        .iter()
        .filter(|skill| skill.name == "golf-examples")
        .flat_map(|skill| skill.files)
        .filter(|file| !file.path.ends_with(".md"))
    {
        let relative = Path::new(".golf/pages").join(file.path);
        if write_asset(
            root,
            &relative,
            "pages",
            Path::new(file.path),
            file.text.as_bytes(),
        )? {
            written.push(shown(&relative));
        }
    }
    let manifest = Path::new(".golf/pages/.golf-build.json");
    let build = serde_json::to_string_pretty(&json!({
        "golf": env!("CARGO_PKG_VERSION"),
        "build": crate::build_id::own(),
    }))? + "\n";
    if write_asset(
        root,
        manifest,
        "pages",
        Path::new(".golf-build.json"),
        build.as_bytes(),
    )? {
        written.push(shown(manifest));
    }
    Ok(written)
}

fn refuse_linked_golf(root: &Path) -> io::Result<()> {
    let golf = Path::new(".golf");
    if through_link(root, &golf.join("guidance-prepared")) {
        return Err(io::Error::other(".golf is inside a linked folder"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use golf_guidance::Section;

    use super::*;

    #[test]
    fn compare_guide_is_listed_and_served() {
        let listed = docs(None).expect("section list is available");
        let names = listed["sections"]
            .as_array()
            .expect("sections are an array")
            .iter()
            .map(|entry| entry["section"].as_str())
            .collect::<Vec<_>>();
        assert_eq!(
            names,
            [
                "workflow",
                "live",
                "api",
                "compare",
                "ids",
                "errors",
                "saved-models"
            ]
            .map(Some)
        );
        let text = docs(Some("compare")).expect("compare section is served");
        assert_eq!(
            text["text"].as_str(),
            docs_text(Some("compare")).ok().as_deref()
        );
        assert!(
            docs_text(None)
                .expect("section list as markdown")
                .contains("- `compare`: ")
        );
    }

    #[test]
    fn live_guide_lists_commands_and_json_fields() {
        let guide = docs_text(Some("live")).expect("live guide is served");
        for command in ["open", "status", "reply", "selection", "stop"] {
            assert!(guide.contains(&format!("golf live {command}")), "{command}");
        }
        for removed in ["message", "close"] {
            assert!(
                !guide.contains(&format!("golf live {removed}")),
                "{removed}"
            );
        }
        for field in ["last_displayed_models", "command_routes", "agent.confirmed"] {
            assert!(guide.contains(&format!("`{field}")), "{field}");
        }
    }

    #[test]
    fn compare_guide_routes_questions_to_supported_interfaces() {
        let guide = docs_text(Some("compare")).expect("compare guide is served");
        for route in [
            "diff(a, b)",
            "d.totals()",
            "match_faces",
            "golf compare-assemblies",
            "contacts",
            "a.overlap(b)",
            "part.features()",
            "assembly.measure",
            "mark_new",
            "effective",
            "automatic",
            "radians",
        ] {
            assert!(guide.contains(route), "missing comparison route: {route}");
        }
    }

    #[test]
    fn comparison_guidance_has_no_removed_api_promises() {
        let guide = docs_text(Some("compare")).expect("compare guide is served");
        for removed in [
            "Diff.face_map",
            "DiffRegion.sources",
            "wall_thickness(",
            ".bores(",
            "compare(a, b",
            "golf compare --before",
        ] {
            assert!(!guide.contains(removed), "removed API in guide: {removed}");
        }
    }

    #[test]
    fn each_section_is_listed_and_found() {
        let listed = docs(None).expect("the list of sections");
        assert_eq!(
            listed["sections"].as_array().map(Vec::len),
            Some(SECTIONS.len())
        );
        let listed_text = docs_text(None).expect("the list of sections as text");
        for Section { name, .. } in SECTIONS {
            let found = docs(Some(name)).expect("a listed section");
            assert!(found["text"].as_str().is_some_and(|t| t.starts_with("# ")));
            assert_eq!(
                docs_text(Some(name)).ok().as_deref(),
                found["text"].as_str()
            );
            assert!(listed_text.contains(&format!("- `{name}`: ")));
        }
        assert_eq!(
            docs(Some("nothing")).map_err(|e| e.kind),
            Err(ErrorKind::NotFound)
        );
        assert_eq!(
            docs_text(Some("nothing")).map_err(|e| e.kind),
            Err(ErrorKind::NotFound)
        );
    }

    #[test]
    fn each_skill_file_is_listed_and_found() {
        let listed = docs(None).expect("the list of sections");
        let names = listed["skills"]
            .as_array()
            .expect("skills are an array")
            .iter()
            .map(|entry| entry["section"].as_str())
            .collect::<Vec<_>>();
        assert_eq!(
            names,
            [
                Some("design-once"),
                Some("golf"),
                Some("golf-cad"),
                Some("golf-review"),
                Some("golf-pages")
            ]
        );
        for retired in ["golf-discuss", "golf-report"] {
            assert_eq!(
                docs(Some(retired)).map_err(|e| e.kind),
                Err(ErrorKind::NotFound)
            );
        }
        let listed_text = docs_text(None).expect("the list of sections as text");
        for skill in plugin_skills() {
            let name = skill["section"]
                .as_str()
                .expect("a plugin skill has a name");
            assert!(listed_text.contains(&format!(
                "- `{name}`: {}",
                skill["about"].as_str().expect("a description")
            )));
            let entry = listed["skills"]
                .as_array()
                .and_then(|skills| skills.iter().find(|s| s["section"] == name))
                .expect("each skill is listed");
            for file in PLUGIN_FILES
                .iter()
                .filter(|file| file.path.starts_with(&format!("{name}/")))
            {
                let path = file.path;
                let text = file.text;
                assert!(
                    entry["files"]
                        .as_array()
                        .is_some_and(|f| f.contains(&json!(path)))
                );
                assert_eq!(docs_text(Some(path)).ok().as_ref(), Some(&text.to_owned()));
                assert!(!text.contains("{wheel_url}"));
            }
            assert_eq!(
                docs(Some(name)).ok().map(|d| d["text"].clone()),
                docs(Some(&format!("{name}/SKILL.md")))
                    .ok()
                    .map(|d| d["text"].clone())
            );
        }
        assert!(listed_text.contains("No setup is required"));
        assert_eq!(
            docs_text(Some("golf-cad")).ok(),
            docs_text(Some("golf-cad/SKILL.md")).ok()
        );
        for (alias, path) in [
            ("api", "golf-cad/reference/api.md"),
            ("workflow", "golf-cad/reference/workflow.md"),
            ("compare", "golf-review/reference/compare.md"),
            ("ids", "golf-cad/reference/ids.md"),
            ("errors", "golf-cad/reference/errors.md"),
            ("saved-models", "golf-cad/reference/saved-models.md"),
            ("live", "golf-cad/reference/live-commands.md"),
        ] {
            assert_eq!(docs_text(Some(alias)).ok(), docs_text(Some(path)).ok());
        }
        assert_eq!(
            docs(Some("golf-examples/nothing.md")).map_err(|e| e.kind),
            Err(ErrorKind::NotFound)
        );
    }

    #[test]
    fn setup_pages_include_every_non_markdown_example_file() {
        let root = scratch("setup-pages");
        write_pages(&root).expect("page files written");
        let pages = root.join(".golf/pages");
        let expected = SKILLS
            .iter()
            .find(|skill| skill.name == "golf-examples")
            .expect("example assets exist");
        for file in expected
            .files
            .iter()
            .filter(|file| !file.path.ends_with(".md"))
        {
            assert_eq!(
                fs::read_to_string(pages.join(file.path)).expect("page asset"),
                file.text
            );
        }
        let build: Value = serde_json::from_slice(
            &fs::read(pages.join(".golf-build.json")).expect("build record"),
        )
        .expect("valid JSON");
        assert_eq!(build["golf"], env!("CARGO_PKG_VERSION"));
        assert_eq!(build["build"], json!(crate::build_id::own()));
        fs::remove_dir_all(root).expect("scratch folder removed");
    }

    #[test]
    fn prepare_refreshes_missing_or_stale_pages_but_keeps_current_edits() {
        let root = scratch("prepare-pages");
        let first = ensure_pages(&root).expect("missing helpers written");
        assert!(first.contains(&".golf/pages/.golf-build.json".to_owned()));
        let helper = root.join(".golf/pages/prepare.py");
        fs::write(&helper, "my current edits\n").expect("edit current helper");
        assert_eq!(
            ensure_pages(&root).expect("current build is unchanged"),
            Vec::<String>::new()
        );
        assert_eq!(
            fs::read_to_string(&helper).expect("current edits kept"),
            "my current edits\n"
        );
        let component = root.join(".golf/pages/components/revisions.js");
        fs::remove_file(&component).expect("remove component");
        ensure_pages(&root).expect("missing component restored");
        assert!(component.is_file());
        assert_eq!(
            fs::read_to_string(root.join(".agents/retired-golf-skills/pages/prepare.py"))
                .expect("edited helper archived"),
            "my current edits\n"
        );
        fs::write(&helper, "edits from an earlier build\n").expect("edit helper again");
        fs::write(
            root.join(".golf/pages/.golf-build.json"),
            r#"{"golf":"old","build":"old"}"#,
        )
        .expect("stale build record");
        ensure_pages(&root).expect("stale build refreshed");
        assert_eq!(
            fs::read_to_string(root.join(".agents/retired-golf-skills/pages-1/prepare.py"))
                .expect("older edits archived"),
            "edits from an earlier build\n"
        );
        assert_eq!(
            ensure_pages(&root).expect("refresh is idempotent"),
            Vec::<String>::new()
        );
        fs::remove_dir_all(root).expect("scratch folder removed");
    }

    #[cfg(unix)]
    #[test]
    fn setup_does_not_write_page_helpers_through_links() {
        let root = scratch("linked-pages");
        let outside = scratch("linked-pages-outside");
        fs::create_dir_all(root.join(".golf")).expect("project folder");
        std::os::unix::fs::symlink(&outside, root.join(".golf/pages")).expect("linked page folder");
        assert!(write_pages(&root).is_err());
        assert!(
            fs::read_dir(&outside)
                .expect("outside folder")
                .next()
                .is_none()
        );
        fs::remove_dir_all(root).expect("scratch folder removed");
        fs::remove_dir_all(outside).expect("outside folder removed");
    }

    /// An empty folder for one test.
    fn scratch(name: &str) -> PathBuf {
        let base = std::env::var_os("TMPDIR").map_or_else(std::env::temp_dir, PathBuf::from);
        let root = base.join(format!("golf-live-guidance-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).expect("a scratch folder");
        root
    }
}
