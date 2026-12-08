/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use clap::CommandFactory;
use golf_guidance::PLUGIN_FILES;
use golf_guidance::SECTIONS;

use crate::Cli;

// Only code spans that start with a command (or a shell prompt), and lines in shell fences.
// This deliberately does not parse prose, JSON, Python, or commands quoted inside other commands.
fn commands(markdown: &str) -> Vec<String> {
    let mut found = Vec::new();
    let mut shell = false;
    let mut fence: Option<&str> = None;
    for line in markdown.lines() {
        let trimmed = line.trim_start();
        if trimmed.starts_with("```") || trimmed.starts_with("~~~") {
            let marker = &trimmed[..3];
            if fence == Some(marker) {
                fence = None;
                shell = false;
            } else if fence.is_none() {
                fence = Some(marker);
                shell = matches!(
                    trimmed[3..].trim(),
                    "sh" | "bash" | "shell" | "console" | "zsh"
                );
            }
            continue;
        }
        if fence.is_some() {
            if shell {
                found.extend(trimmed.split('|').filter_map(command_line));
            }
            continue;
        }
        // A code span cannot cross a line in these plugin files. Ignore double-backtick spans.
        let mut remainder = line;
        while let Some(start) = remainder.find('`') {
            remainder = &remainder[start + 1..];
            if remainder.starts_with('`') {
                remainder = &remainder[1..];
                continue;
            }
            let Some(end) = remainder.find('`') else {
                break;
            };
            if !remainder[end + 1..].starts_with('`') {
                found.extend(remainder[..end].split('|').filter_map(command_line));
            }
            remainder = &remainder[end + 1..];
        }
    }
    found
}

fn command_line(line: &str) -> Option<String> {
    let line = line.trim();
    let line = line.strip_prefix("$ ").unwrap_or(line);
    let line = line.strip_prefix("golf")?;
    if !line.is_empty() && !line.starts_with(char::is_whitespace) {
        return None;
    }
    // A closing > in <placeholder> is not a shell redirect.
    let mut placeholder = false;
    let mut end = line.len();
    for (at, ch) in line.char_indices() {
        if ch == '<'
            && line[at + 1..]
                .find('>')
                .is_some_and(|close| !line[at + 1..at + 1 + close].contains(char::is_whitespace))
        {
            placeholder = true;
        } else if ch == '>' && placeholder {
            placeholder = false;
        } else if ch == '<' || ch == '>' {
            end = at;
            break;
        }
    }
    let line = line[..end].trim();
    Some(if line.is_empty() {
        "golf".to_owned()
    } else {
        format!("golf {line}")
    })
}

fn check(command: &str) -> Result<(), String> {
    let mut cli = Cli::command();
    let words = command.split_whitespace().skip(1);
    let mut path = String::from("golf");
    let mut previous = Vec::new();
    let mut value_after_flag = false;
    for word in words {
        if value_after_flag {
            value_after_flag = false;
            if !word.trim_start_matches('[').starts_with("--") {
                continue;
            }
        }
        if word == "..." || word == "…" || word == "\\" {
            continue;
        }
        let word = word.trim_matches(|c| c == '[' || c == ']' || c == ',' || c == ';');
        if word.starts_with('<') || word.starts_with('…') {
            continue;
        }
        if let Some(flag) = word.strip_prefix("--") {
            let flag = flag.split('=').next().unwrap_or(flag);
            if flag == "help" || (flag == "version" && path == "golf") {
                continue;
            }
            let arg = cli
                .get_arguments()
                .chain(
                    previous
                        .iter()
                        .flat_map(|parent: &clap::Command| parent.get_arguments()),
                )
                .find(|arg| arg.get_long() == Some(flag))
                .ok_or_else(|| format!("unknown flag --{flag} at {path}"))?;
            value_after_flag = !word.contains('=') && arg.get_action().takes_values();
            continue;
        }
        if let Some(child) = cli.find_subcommand(word).cloned() {
            previous.push(cli);
            cli = child;
            path.push(' ');
            path.push_str(word);
        } else if path == "golf" && !word.starts_with('-') {
            return Err(format!("unknown subcommand {word}"));
        } else if path == "golf docs" && !word.starts_with('-') {
            let topic = word.trim_matches(|c: char| c == '.' || c == ',' || c == ')');
            if !SECTIONS.iter().any(|section| section.name == topic)
                && !PLUGIN_FILES
                    .iter()
                    .any(|file| file.path == format!("{topic}/SKILL.md") || file.path == topic)
            {
                return Err(format!("unknown docs topic {topic}"));
            }
        } else if cli.get_subcommands().next().is_some()
            && !cli.get_arguments().any(|arg| arg.is_positional())
            && !word.starts_with('-')
        {
            return Err(format!("unknown subcommand {word} at {path}"));
        }
    }
    Ok(())
}

#[test]
fn extracts_quoted_shell_commands() {
    let sample = "Use `golf build part.py:build --out build/first` and `golf build`/`analyse`.\n\
        Plain golf bogus is not a command.\n\
        ```bash\n$ golf page prepare --out <folder> | tee log\ngolf docs api > out\nprintf 'data' | golf live post findings < input\n```\n\
        ```python\ngolf invalid\n```";
    assert_eq!(
        commands(sample),
        [
            "golf build part.py:build --out build/first",
            "golf build",
            "golf page prepare --out <folder>",
            "golf docs api",
            "golf live post findings",
        ]
    );
}

#[test]
fn rejects_unknown_commands_flags_and_docs_topics() {
    assert_eq!(
        check("golf page missing").expect_err("unknown nested command must fail"),
        "unknown subcommand missing at golf page"
    );
    assert_eq!(
        check("golf live open --not-a-flag").expect_err("unknown nested flag must fail"),
        "unknown flag --not-a-flag at golf live open"
    );
    assert_eq!(
        check("golf docs not-a-topic").expect_err("unknown docs topic must fail"),
        "unknown docs topic not-a-topic"
    );
    assert_eq!(check("golf --version"), Ok(()));
    assert_eq!(
        check("golf live open --version").expect_err("version is only a root flag"),
        "unknown flag --version at golf live open"
    );
    assert_eq!(check("golf docs golf-cad/reference/api.md"), Ok(()));
    assert_eq!(check("golf docs golf-pages"), Ok(()));
    assert_eq!(check("golf live post <name> [--clear]"), Ok(()));
}

#[test]
fn plugin_commands_match_cli_and_docs() {
    let mut failures = Vec::new();
    let mut checked = 0;
    for file in PLUGIN_FILES {
        for command in commands(file.text) {
            checked += 1;
            if let Err(problem) = check(&command) {
                failures.push(format!("{}: {command}: {problem}", file.path));
            }
        }
    }
    assert!(checked > 0, "the plugin must contain quoted golf commands");
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}
