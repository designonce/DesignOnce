/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! The plugin's `golf docs api` guide mentions every public script API declaration.

use std::collections::BTreeSet;

/// Classes used by the worker rather than modelling scripts.
const LEFT_OUT: [&str; 5] = ["Session", "Run", "Renderer", "Reply", "Output"];

/// Each word in the text's code: its inline code and its code blocks.
fn words_in_code(text: &str) -> BTreeSet<&str> {
    text.split('`')
        .skip(1)
        .step_by(2)
        .flat_map(|code| code.split(|c: char| !(c.is_alphanumeric() || c == '_')))
        .filter(|w| !w.is_empty())
        .collect()
}

fn name(rest: &str) -> String {
    rest.chars()
        .take_while(|c| c.is_alphanumeric() || *c == '_')
        .collect()
}

/// Each class, public method and function of the stub, as `Class`, `Class.method` or `function`.
fn declared(stub: &str) -> Vec<String> {
    stub.lines()
        .scan(None::<String>, |class, line| {
            let found = if let Some(rest) = line.strip_prefix("class ") {
                *class = Some(name(rest));
                Some(name(rest))
            } else if let Some(rest) = line.strip_prefix("def ") {
                *class = None;
                Some(name(rest))
            } else if let (Some(rest), Some(class)) = (line.strip_prefix("    def "), class) {
                (!rest.starts_with('_')).then(|| format!("{class}.{}", name(rest)))
            } else {
                None
            };
            Some(found)
        })
        .flatten()
        .collect()
}

/// Each class's methods that are called on a value of it, not on the class.
fn instance_methods(stub: &str) -> BTreeSet<(String, String)> {
    let mut class = None::<String>;
    let mut is_static = false;
    let mut found = BTreeSet::new();
    for line in stub.lines() {
        if let Some(rest) = line.strip_prefix("class ") {
            class = Some(name(rest));
        } else if line.starts_with("def ") {
            class = None;
        } else if line.trim() == "@staticmethod" {
            is_static = true;
            continue;
        } else if let (Some(rest), Some(class)) = (line.strip_prefix("    def "), &class)
            && !is_static
            && !rest.starts_with('_')
        {
            found.insert((class.clone(), name(rest)));
        }
        is_static = false;
    }
    found
}

fn violations(stub: &str, api: &str) -> Vec<String> {
    let mut failures = Vec::new();
    let methods = instance_methods(stub);
    let on_class = api
        .split('`')
        .skip(1)
        .step_by(2)
        .flat_map(|code| {
            code.split(|c: char| !(c.is_alphanumeric() || c == '_' || c == '.'))
                .filter_map(|word| word.split_once('.'))
        })
        .filter(|(class, method)| methods.contains(&(class.to_string(), method.to_string())))
        .collect::<BTreeSet<_>>();
    failures.extend(
        on_class.into_iter().map(|(class, method)| {
            format!("calls {class}.{method} on its class; call it on a value")
        }),
    );
    let declarations = declared(stub);
    failures.extend(
        LEFT_OUT
            .iter()
            .filter(|name| !declarations.iter().any(|d| d == **name))
            .map(|name| format!("LEFT_OUT names absent class {name}")),
    );
    let mentioned = words_in_code(api);
    failures.extend(
        declarations
            .iter()
            .filter(|qualified| {
                let mut parts = qualified.split('.');
                let first = parts.next().unwrap_or_default();
                let word = parts.next().unwrap_or(first);
                !mentioned.contains(word) && !LEFT_OUT.contains(&first)
            })
            .map(|qualified| format!("does not mention {qualified}; add it to the API guide")),
    );
    failures
}

#[cfg(not(test))]
fn main() -> std::io::Result<std::process::ExitCode> {
    let path = std::env::var_os("GOLF_PY_STUB")
        .ok_or_else(|| std::io::Error::other("GOLF_PY_STUB must name golf_py.pyi"))?;
    let stub = std::fs::read_to_string(path)?;
    let failures = violations(
        &stub,
        include_str!("../../../plugins/design-once/skills/golf-cad/reference/api.md"),
    );
    let prefix = if std::path::Path::new("oss/golf_live").is_dir() {
        "oss/"
    } else {
        ""
    };
    for failure in &failures {
        eprintln!(
            "{prefix}golf_live/plugins/design-once/skills/golf-cad/reference/api.md:1: {failure}"
        );
    }
    Ok(if failures.is_empty() {
        std::process::ExitCode::SUCCESS
    } else {
        std::process::ExitCode::FAILURE
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const WORKER: &str =
        "class Session:\nclass Run:\nclass Renderer:\nclass Reply:\nclass Output:\n";

    #[test]
    fn requires_public_script_api_but_excludes_worker_classes_and_private_methods() {
        let stub = format!(
            "{WORKER}class Part:\n    def moved(self): ...\n    def _hidden(self): ...\ndef box(): ...\n"
        );
        assert_eq!(
            violations(&stub, "`Part` `box()`"),
            ["does not mention Part.moved; add it to the API guide"]
        );
        assert_eq!(
            violations(&stub, "`Part` `part.moved()` `box()`"),
            Vec::<String>::new()
        );
    }

    #[test]
    fn rejects_instance_calls_on_classes_but_accepts_static_calls() {
        let stub = format!(
            "{WORKER}class Part:\n    @staticmethod\n    def box(): ...\n    def moved(self): ...\n"
        );
        assert_eq!(
            violations(&stub, "`Part.box()` `Part.moved()`"),
            ["calls Part.moved on its class; call it on a value"]
        );
        assert_eq!(
            violations(&stub, "`Part.box()` `part.moved()`"),
            Vec::<String>::new()
        );
    }

    #[test]
    fn rejects_stale_worker_exclusions() {
        assert_eq!(
            violations(&WORKER.replace("class Reply:\n", ""), ""),
            ["LEFT_OUT names absent class Reply"]
        );
    }
}
