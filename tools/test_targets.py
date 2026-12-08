#!/usr/bin/env python3
# Copyright (C) 2026 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0

"""Check test declarations and maintain empty Rust unit-test harnesses."""

import argparse
import ast
from collections import defaultdict
import json
from pathlib import Path
import re
import subprocess
import sys
from typing import Any


AUTO_UNITTEST = "# bargo: no unit tests"
RUST_TOKEN = re.compile(
    r'//[^\n]*|/\*|(?:b|c)?r(?P<hashes>\#{0,255})"[\s\S]*?"(?P=hashes)'
    r'|(?:b|c)?"(?:\\[\s\S]|[^"\\])*"|b?\'(?:\\[^\n]|[^\'\\\n])\''
    r"|[A-Za-z_]\w*|[^\s]"
)
BUILTIN_ATTRIBUTES = {
    "allow",
    "deny",
    "warn",
    "forbid",
    "expect",
    "cfg",
    "cfg_attr",
    "derive",
    "doc",
    "repr",
    "inline",
    "cold",
    "must_use",
    "non_exhaustive",
    "default",
    "track_caller",
    "no_mangle",
    "export_name",
    "link",
    "link_name",
    "link_section",
    "deprecated",
    "unsafe",
    "error",
    "from",
    "source",
    "backtrace",
    "serde",
}
EXPRESSION_MACROS = {
    "assert",
    "assert_eq",
    "assert_ne",
    "debug_assert",
    "debug_assert_eq",
    "debug_assert_ne",
    "panic",
    "unreachable",
    "unimplemented",
    "todo",
    "format",
    "format_args",
    "write",
    "writeln",
    "print",
    "println",
    "eprint",
    "eprintln",
    "vec",
    "matches",
    "dbg",
    "env",
    "option_env",
    "include_str",
    "include_bytes",
    "concat",
    "stringify",
    "file",
    "line",
    "column",
    "module_path",
    "cfg",
}
KNOWN_DERIVES = {
    "derive",
    "Clone",
    "Copy",
    "Debug",
    "Default",
    "PartialEq",
    "Eq",
    "PartialOrd",
    "Ord",
    "Hash",
    "serde",
    "Serialize",
    "Deserialize",
    "thiserror",
    "Error",
    "Component",
    "Resource",
}


def may_have_tests(source: str) -> bool:
    """Unknown attributes, macros and includes retain the harness; strings and comments do not."""
    tokens = []
    offset = 0
    while match := RUST_TOKEN.search(source, offset):
        token = match.group()
        offset = match.end()
        if token == "/*":
            depth = 1
            while depth:
                comment = re.search(r"/\*|\*/", source[offset:])
                if comment is None:
                    return True
                depth += 1 if comment.group() == "/*" else -1
                offset += comment.end()
        elif token.startswith("//") or '"' in token or (token.endswith("'") and len(token) > 1):
            continue
        else:
            tokens.append(token)
    for i, token in enumerate(tokens):
        if token in {"macro_rules", "macro"}:
            return True
        if token == "#":
            start = i + 1 + (tokens[i + 1 : i + 2] == ["!"])
            if tokens[start : start + 1] != ["["]:
                return True
            end = start + 1
            depth = 1
            while end < len(tokens) and depth:
                depth += (tokens[end] == "[") - (tokens[end] == "]")
                end += 1
            attribute = tokens[start + 1 : end - 1]
            if not attribute or depth or attribute[0] not in BUILTIN_ATTRIBUTES:
                return True
            if attribute[0] == "derive" and any(
                re.fullmatch(r"[A-Za-z_]\w*", part) and part not in KNOWN_DERIVES for part in attribute
            ):
                return True
            if attribute[0] in {"cfg", "cfg_attr"}:
                # cfg_attr can introduce a custom test attribute.
                if "test" in attribute or attribute[0] == "cfg_attr":
                    return True
        if (
            token == "!"
            and i
            and tokens[i + 1 : i + 2] in [["("], ["["], ["{"]]
            and re.fullmatch(r"[A-Za-z_]\w*", tokens[i - 1])
            and tokens[i - 1] not in {"if", "while", "return", "else", "break", "continue", "in"}
        ):
            if tokens[i - 1] not in EXPRESSION_MACROS:
                return True
    return False


def query(patterns: list[str], attributes: list[str] | None = None) -> dict[str, Any]:
    command = ["buck2", "uquery", "%Ss", *patterns, "--json"]
    if attributes is None:
        command.append("--output-all-attributes")
    else:
        for attribute in attributes:
            command += ["--output-attribute", attribute]
    return json.loads(subprocess.run(command, stdout=subprocess.PIPE, text=True, check=True).stdout)


def alias_destination(target: dict[str, Any]) -> str | None:
    actual = target.get("actual")
    # uquery returns the owner of a subtarget, not the selected subtarget's providers.
    if target.get("buck.type") == "alias" and isinstance(actual, str) and "[" not in actual:
        return actual
    return None


def resolve_alias(label: str, graph: dict[str, Any]) -> str:
    seen = set()
    while graph.get(label, {}).get("buck.type") == "alias":
        if label in seen:
            raise ValueError(f"alias cycle at {label}")
        seen.add(label)
        target = graph[label]
        # A target modifier can make an alias a distinct configured execution.
        actual = alias_destination(target)
        if actual is None:
            break
        if target.get("modifiers") or target.get("buck.tree_modifiers") != graph.get(actual, {}).get(
            "buck.tree_modifiers"
        ):
            break
        label = actual
    return label


def deduplicate(patterns: list[str]) -> tuple[list[str], list[str]]:
    attributes = ["buck.type", "actual", "modifiers", "buck.tree_modifiers"]
    graph = query(patterns, attributes)
    selected = list(graph)
    pending = {actual for value in graph.values() if (actual := alias_destination(value)) is not None} - graph.keys()
    while pending:
        extra = query(sorted(pending), attributes)
        if not pending <= extra.keys():
            raise ValueError(f"Buck did not resolve alias destinations: {', '.join(sorted(pending - extra.keys()))}")
        graph.update(extra)
        pending = {
            actual for value in extra.values() if (actual := alias_destination(value)) is not None
        } - graph.keys()
    # Only the original selection, plus aliases' destinations, should be tested.
    owners: dict[str, list[str]] = defaultdict(list)
    for label in selected:
        owners[resolve_alias(label, graph)].append(label)
    warnings = [
        f"duplicate test selection: {', '.join(labels)} resolve to {target}; selecting it once"
        for target, labels in sorted(owners.items())
        if len(labels) > 1 and "test" in graph.get(target, {}).get("buck.type", "")
    ]
    return sorted(owners), warnings


def duplicate_sources(graph: dict[str, Any]) -> list[str]:
    groups: dict[str, list[str]] = defaultdict(list)
    for label, target in graph.items():
        if target.get("buck.type") != "rust_test":
            continue
        # Different dependencies can intentionally exercise different implementations. These are
        # warnings, not automatic deletions; feature differences are separate test configurations.
        signature = {
            key: target.get(key)
            for key in (
                "crate_root",
                "srcs",
                "mapped_srcs",
                "features",
                "rustc_flags",
                "env",
                "run_env",
                "default_target_platform",
                "target_compatible_with",
                "modifiers",
            )
        }
        signature["package"] = label.rsplit(":", 1)[0]
        for key in ("srcs", "features", "target_compatible_with"):
            if isinstance(signature[key], list):
                signature[key] = sorted(signature[key], key=str)
        groups[json.dumps(signature, sort_keys=True)].append(label)
    return [
        f"duplicate Rust test source/configuration: {', '.join(sorted(labels))}; "
        "check whether their dependency variants justify running both"
        for labels in groups.values()
        if len(labels) > 1
    ]


def source_path(label: str, roots: dict[str, Path]) -> Path | None:
    cell, separator, relative = label.partition("//")
    if not separator or cell not in roots or ":" in relative:
        return None
    return roots[cell] / relative.lstrip("/")


def unit_test_edits(text: str, package: str, graph: dict[str, Any], roots: dict[str, Path]) -> str:
    """Edit only literal rust_library/rust_binary declarations with known, local sources."""
    tree = ast.parse(text)
    lines = text.splitlines(keepends=True)
    edits: list[tuple[int, int, str]] = []
    wrappers = set()
    for node in ast.walk(tree):
        if isinstance(node, ast.Call) and isinstance(node.func, ast.Name) and node.func.id == "load":
            if (
                node.args
                and isinstance(node.args[0], ast.Constant)
                and str(node.args[0].value).endswith(":rust_library.bzl")
            ):
                wrappers.update(
                    arg.value
                    for arg in node.args[1:]
                    if isinstance(arg, ast.Constant) and arg.value in {"rust_library", "rust_binary"}
                )
                wrappers.update(
                    arg.arg
                    for arg in node.keywords
                    if arg.arg is not None
                    and isinstance(arg.value, ast.Constant)
                    and arg.value.value in {"rust_library", "rust_binary"}
                )
    for node in ast.walk(tree):
        if not isinstance(node, ast.Call) or not isinstance(node.func, ast.Name):
            continue
        if node.func.id not in wrappers:
            continue
        args = {arg.arg: arg.value for arg in node.keywords}
        name = args.get("name")
        if not isinstance(name, ast.Constant) or not isinstance(name.value, str):
            continue
        setting = args.get("unittest")
        managed = setting is not None and AUTO_UNITTEST in lines[setting.lineno - 1]
        if setting is not None and not managed:
            continue
        target = graph.get(f"{package}:{name.value}", {})
        if target.get("proc_macro") or target.get("default_target_platform") in (
            "oss//build/platforms:wasm32",
            "root//build/platforms:wasm32",
        ):
            continue
        sources = target.get("srcs")
        if not isinstance(sources, list) or not all(isinstance(src, str) for src in sources):
            if managed:
                assert setting is not None
                edits.append((setting.lineno - 1, setting.lineno, ""))
            continue
        paths = [source_path(src, roots) for src in sources if src.endswith(".rs")]
        mapped = target.get("mapped_srcs", {})
        # Generated/mapped Rust can contain tests that cannot be read from the checkout.
        unknown = not paths or any(path is None or not path.is_file() for path in paths)
        unknown |= any(source_path(src, roots) is None for src in sources)
        unknown |= not isinstance(mapped, dict) or any(str(dest).endswith(".rs") for dest in mapped.values())
        needed = unknown or any(may_have_tests(path.read_text()) for path in paths if path is not None)
        if managed and needed:
            assert setting is not None
            edits.append((setting.lineno - 1, setting.lineno, ""))
        elif not managed and not needed:
            # Insert after a standalone name argument; leave unusual formatting for an explicit setting.
            line = lines[name.lineno - 1]
            if re.fullmatch(r'\s*name\s*=\s*[\'"].*?[\'"],\s*\n', line):
                indent = line[: len(line) - len(line.lstrip())]
                edits.append((name.lineno, name.lineno, f"{indent}unittest = False,  {AUTO_UNITTEST}\n"))
    for start, end, replacement in sorted(edits, reverse=True):
        lines[start:end] = [replacement] if replacement else []
    return "".join(lines)


def maintain_units(graph: dict[str, Any], roots: dict[str, Path], fix: bool) -> bool:
    packages = {
        label.rsplit(":", 1)[0]
        for label, target in graph.items()
        if target.get("buck.type") in {"rust_library", "rust_binary"}
    }
    passed = True
    for package in sorted(packages):
        cell, _, relative = package.partition("//")
        file = roots[cell] / relative / "BUCK"
        text = file.read_text()
        try:
            updated = unit_test_edits(text, package, graph, roots)
        except SyntaxError:
            # Starlark declarations not representable by Python's AST need explicit settings.
            continue
        if text != updated:
            print(f"{'Updating' if fix else 'Out-of-date unit-test settings:'} {file}", file=sys.stderr)
            if fix:
                file.write_text(updated)
            else:
                passed = False
    return passed


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--fix-unit-tests", action="store_true")
    args = parser.parse_args()
    config = json.loads(
        subprocess.run(
            ["buck2", "audit", "config", "--json", "ainc.ci_cells"],
            capture_output=True,
            text=True,
            check=True,
        ).stdout
    )
    graph = query([f"{cell}//..." for cell in config["ainc.ci_cells"].split()])
    roots = {
        name: Path(path)
        for name, path in json.loads(
            subprocess.run(
                ["buck2", "audit", "cell", "--json"],
                capture_output=True,
                text=True,
                check=True,
            ).stdout
        ).items()
    }
    for warning in duplicate_sources(graph):
        print(f"warning: {warning}", file=sys.stderr)
    return 0 if maintain_units(graph, roots, args.fix_unit_tests) else 1


if __name__ == "__main__":
    sys.exit(main())
