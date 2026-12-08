/* Copyright (C) 2023 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use std::collections::HashMap;
use std::collections::HashSet;
use std::fs;
use std::io::Read;
use std::io::Seek;
use std::io::Write;

use rustfix::CodeFix;
use rustfix::Filter;
use rustfix::Solution;

#[derive(serde::Deserialize, Debug)]
struct PreDecode {
    #[serde(default)]
    level: Option<String>,
    #[serde(rename = "$message_type")]
    message_type: String,

    message: String,

    #[serde(flatten)]
    _other: serde_json::Value,
}

fn main() {
    let mut files = HashMap::<_, Vec<_>>::new();
    for line in std::io::stdin().lines() {
        let line = line.unwrap();
        let Ok(json) = serde_json::from_str::<PreDecode>(&line) else {
            continue;
        };
        if json.message_type == "buck_target" {
            eprintln!("Processing fixes for {}", json.message);
        }
        if json.message_type != "diagnostic" {
            continue;
        }
        if json.level.is_none() {
            continue;
        }
        if line.trim().is_empty() {
            continue;
        }
        let fixes =
            rustfix::get_suggestions_from_json(&line, &HashSet::new(), Filter::Everything).unwrap();

        for fix in fixes {
            for solution in fix.solutions {
                for replacement in solution.replacements {
                    let file_name = replacement.snippet.file_name.clone();
                    files.entry(file_name).or_default().push(replacement);
                }
            }
        }
    }
    for (file, replacements) in files {
        let mut file = fs::File::options()
            .create(false)
            .read(true)
            .write(true)
            .open(&file)
            .unwrap();
        let mut contents = String::new();
        file.read_to_string(&mut contents).unwrap();
        let mut code_fix = CodeFix::new(&contents);
        let solution = Solution {
            message: "Apply all suggestions".to_owned(),
            replacements,
        };
        code_fix.apply_solution(&solution).unwrap();
        let output = code_fix.finish().unwrap();
        file.rewind().unwrap();
        file.set_len(0).unwrap();
        file.write_all(output.as_bytes()).unwrap();
    }
}
