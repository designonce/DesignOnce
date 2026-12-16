/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use std::path::Path;
use std::path::PathBuf;

use golf_live_protocol::AssemblyCompareOptions;
use golf_live_protocol::CompareAssemblies;
use golf_live_protocol::ErrorKind;
use golf_live_protocol::ErrorReply;
use serde_json::Value;

#[derive(clap::Args)]
pub struct Args {
    old: String,
    new: String,
    #[arg(long)]
    corrections: Option<PathBuf>,
    /// Complete pair-options JSON file inside the project (--project); symlinks must resolve inside it.
    #[arg(long)]
    pair_options: Option<PathBuf>,
    #[arg(long)]
    default_tolerance: Option<f64>,
    #[arg(long)]
    exhaustive_pair_limit: Option<usize>,
    #[arg(long)]
    max_posting_visits: Option<usize>,
    #[arg(long)]
    max_candidates: Option<usize>,
    #[arg(long)]
    max_part_pairs: Option<usize>,
    #[arg(long)]
    max_reuse_checks: Option<usize>,
    #[arg(long)]
    max_geometry_groups: Option<usize>,
    #[arg(long)]
    max_group_members: Option<usize>,
    #[arg(long)]
    max_group_details: Option<usize>,
    #[arg(long)]
    max_group_checks: Option<usize>,
    #[arg(long)]
    max_classifications: Option<usize>,
    #[arg(long)]
    max_context_checks: Option<usize>,
    #[arg(long)]
    max_occurrence_checks: Option<usize>,
    /// World movement distance tolerance in millimetres.
    #[arg(long)]
    position_tolerance: Option<f64>,
    /// World movement rotation tolerance in radians.
    #[arg(long)]
    angle_tolerance: Option<f64>,
    #[arg(long)]
    max_candidate_details: Option<usize>,
    #[arg(long)]
    max_alternatives: Option<usize>,
    #[arg(long)]
    max_group_diagnostics: Option<usize>,
    #[arg(long)]
    max_parent_entity_details: Option<usize>,
}

pub fn input(root: &Path, path: &Path) -> Result<PathBuf, ErrorReply> {
    let resolved = root.join(path).canonicalize().map_err(|error| {
        ErrorReply::new(
            ErrorKind::Io,
            format!("reading {}: {error}", path.display()),
        )
    })?;
    if !resolved.starts_with(root) {
        return Err(ErrorReply::new(
            ErrorKind::BadRequest,
            format!(
                "input {} must be inside the project {}; put the file under --project (symlinks must resolve there)",
                path.display(),
                root.display()
            ),
        ));
    }
    Ok(resolved)
}

impl Args {
    pub fn request(self, root: &Path) -> Result<CompareAssemblies, ErrorReply> {
        let read = |path: &PathBuf| {
            let path = input(root, path)?;
            let bytes = std::fs::read(&path).map_err(|error| {
                ErrorReply::new(
                    ErrorKind::Io,
                    format!("reading {}: {error}", path.display()),
                )
            })?;
            let value: Value = serde_json::from_slice(&bytes).map_err(|error| {
                ErrorReply::new(
                    ErrorKind::BadRequest,
                    format!("reading {} as JSON: {error}", path.display()),
                )
            })?;
            if !value.is_object() {
                return Err(ErrorReply::new(
                    ErrorKind::BadRequest,
                    format!("{} must contain a JSON object", path.display()),
                ));
            }
            Ok(value)
        };
        if [
            self.default_tolerance,
            self.position_tolerance,
            self.angle_tolerance,
        ]
        .into_iter()
        .flatten()
        .any(|value| !value.is_finite())
        {
            return Err(ErrorReply::new(
                ErrorKind::BadRequest,
                "tolerances must be finite",
            ));
        }
        Ok(CompareAssemblies {
            old: self.old,
            new: self.new,
            corrections: self.corrections.as_ref().map(read).transpose()?,
            options: AssemblyCompareOptions {
                pair_options: self.pair_options.as_ref().map(read).transpose()?,
                default_tolerance: self.default_tolerance,
                exhaustive_pair_limit: self.exhaustive_pair_limit,
                max_posting_visits: self.max_posting_visits,
                max_candidates: self.max_candidates,
                max_part_pairs: self.max_part_pairs,
                max_reuse_checks: self.max_reuse_checks,
                max_geometry_groups: self.max_geometry_groups,
                max_group_members: self.max_group_members,
                max_group_details: self.max_group_details,
                max_group_checks: self.max_group_checks,
                max_classifications: self.max_classifications,
                max_context_checks: self.max_context_checks,
                max_occurrence_checks: self.max_occurrence_checks,
                position_tolerance: self.position_tolerance,
                angle_tolerance: self.angle_tolerance,
                max_candidate_details: self.max_candidate_details,
                max_alternatives: self.max_alternatives,
                max_group_diagnostics: self.max_group_diagnostics,
                max_parent_entity_details: self.max_parent_entity_details,
            },
        })
    }
}

#[cfg(test)]
mod tests {
    use clap::CommandFactory;
    use clap::Parser;
    use serde_json::json;

    use super::*;

    #[test]
    fn compare_assembly_options_preserve_zero_and_cli_units() {
        let mut words = vec![
            "golf".to_owned(),
            "compare-assemblies".into(),
            "old.step".into(),
            "new.step".into(),
        ];
        let schema = AssemblyCompareOptions::schema();
        let properties = schema["properties"].as_object().expect("option properties");
        properties
            .keys()
            .filter(|name| *name != "pair_options")
            .for_each(|name| {
                words.push(format!("--{}", name.replace('_', "-")));
                words.push(
                    if name == "angle_tolerance" {
                        "0.01"
                    } else {
                        "0"
                    }
                    .into(),
                );
            });
        let cli = crate::Cli::try_parse_from(words).expect("every option parses");
        let (_, request) =
            crate::tool(cli.command, Path::new(".")).expect("numeric options convert");
        assert_eq!(request["options"]["angle_tolerance"], json!(0.01));
        properties
            .iter()
            .filter(|(_, schema)| schema["type"] == "integer")
            .for_each(|(name, _)| {
                assert_eq!(request["options"][name], json!(0), "{name}");
            });
    }

    #[test]
    fn compare_help_explains_project_local_pair_options() {
        let mut cli = crate::Cli::command();
        let help = cli
            .find_subcommand_mut("compare-assemblies")
            .expect("compare subcommand")
            .render_long_help()
            .to_string();
        assert!(help.contains("Complete pair-options JSON file inside the project (--project)"));
    }

    #[test]
    fn compare_paths_are_project_relative_and_contained() {
        let directory =
            std::env::temp_dir().join(format!("golf-compare-paths-{}", std::process::id()));
        let root = directory.join("project");
        std::fs::create_dir_all(&root).expect("project folder");
        let root = root.canonicalize().expect("canonical root");
        let file = root.join("pièce with spaces.step");
        std::fs::write(&file, b"STEP").expect("inside file");
        assert_eq!(
            input(&root, Path::new("pièce with spaces.step")).expect("relative"),
            file
        );
        assert_eq!(input(&root, &file).expect("absolute"), file);
        let outside = directory.join("outside.step");
        std::fs::write(&outside, b"STEP").expect("outside file");
        let error = input(&root, &outside).expect_err("outside refused");
        assert_eq!(error.kind, ErrorKind::BadRequest);
        assert!(
            error
                .message
                .contains(&format!("inside the project {}", root.display()))
        );
        assert!(error.message.contains("--project"));
        assert_eq!(
            input(&root, Path::new("../outside.step"))
                .expect_err("escape refused")
                .kind,
            ErrorKind::BadRequest
        );
        assert_eq!(
            input(&root, Path::new("missing.step"))
                .expect_err("missing file")
                .kind,
            ErrorKind::Io
        );
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(&file, root.join("inside.step")).expect("inside link");
            std::os::unix::fs::symlink(&outside, root.join("escape.step")).expect("outside link");
            assert_eq!(
                input(&root, Path::new("inside.step")).expect("inside link allowed"),
                file
            );
            assert_eq!(
                input(&root, Path::new("escape.step"))
                    .expect_err("link escape refused")
                    .kind,
                ErrorKind::BadRequest
            );
        }
        std::fs::remove_dir_all(directory).expect("remove scratch");
    }
}
