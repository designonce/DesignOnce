# Copyright (C) 2026 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0

"""Runs ty as the python toolchain's type_checker.

Invoked as `<type_checker> <config.json> --output <result.json>`. The config lists source and
dependency manifests, each a JSON list of `[dest, artifact, origin]`. ty resolves imports from
directories, so both are laid out by `dest` in a scratch tree of symlinks, and only the sources are
checked. Diagnostics are written in the same shape as `pyrefly buck-check`.
"""

import argparse
import json
import os
import subprocess
import sys
import tempfile
from pathlib import Path
from typing import Any

from ainc_python.wheel_scripts import wheel_script

# ty's gitlab output reports these severities.
SEVERITIES = {
    "blocker": "error",
    "critical": "error",
    "major": "error",
    "minor": "warn",
    "info": "info",
}


def read_manifest(path: str) -> list[tuple[str, str]]:
    with open(path, encoding="utf-8") as f:
        return [(dest, artifact) for dest, artifact, _origin in json.load(f)]


def link_tree(root: Path, manifests: list[str]) -> dict[Path, str]:
    """Symlink every manifest entry into `root` at its dest. Returns the link path for each artifact."""
    links = {}
    for manifest in manifests:
        for dest, artifact in read_manifest(manifest):
            link = root / dest
            link.parent.mkdir(parents=True, exist_ok=True)
            if not link.exists():
                link.symlink_to(os.path.abspath(artifact))
            links[link] = artifact
    return links


def check(config: dict[str, Any], scratch: Path) -> list[dict[str, Any]]:
    root = scratch / "root"
    root.mkdir()
    # An empty config file stops ty walking up from the scratch tree to the repo's pyproject.toml.
    ty_toml = scratch / "ty.toml"
    ty_toml.touch()

    sources = link_tree(root, config.get("sources") or [])
    link_tree(root, config.get("dependencies") or [])
    checked = {link: artifact for link, artifact in sources.items() if link.suffix in (".py", ".pyi")}
    if not checked:
        return []

    cmd = [
        str(wheel_script("ty", "ty")),
        "check",
        "--project",
        str(root),
        "--config-file",
        str(ty_toml),
        "--output-format",
        "gitlab",
        "--exit-zero",
        "--no-progress",
        "--color",
        "never",
        "--python-version",
        config.get("py_version") or "3.12",
    ]
    if config.get("system_platform"):
        cmd += ["--python-platform", config["system_platform"]]
    if config.get("typeshed"):
        typeshed = scratch / "typeshed"
        typeshed.mkdir()
        link_tree(typeshed, [config["typeshed"]])
        cmd += ["--typeshed", str(typeshed)]
    cmd += [str(link) for link in checked]

    proc = subprocess.run(cmd, capture_output=True, text=True, cwd=scratch)
    if proc.returncode != 0:
        raise RuntimeError(f"ty exited with code {proc.returncode}:\n{proc.stderr}")

    by_link = {os.path.relpath(link, scratch): artifact for link, artifact in checked.items()}
    errors = []
    for diagnostic in json.loads(proc.stdout or "[]"):
        location = diagnostic.get("location", {})
        begin = location.get("positions", {}).get("begin", {})
        rule = diagnostic.get("check_name", "unknown")
        path = location.get("path", "")
        errors.append(
            {
                "line": begin.get("line", 1),
                "column": begin.get("column", 1),
                "stop_line": location.get("positions", {}).get("end", {}).get("line", begin.get("line", 1)),
                "stop_column": location.get("positions", {}).get("end", {}).get("column", begin.get("column", 1)),
                "path": by_link.get(path, path),
                "code": rule,
                "name": rule,
                "description": diagnostic.get("description", ""),
                "severity": SEVERITIES.get(diagnostic.get("severity"), "error"),
            }
        )
    return errors


def main() -> int:
    parser = argparse.ArgumentParser()
    parser.add_argument("config")
    parser.add_argument("--output", required=True)
    args = parser.parse_args()

    with open(args.config, encoding="utf-8") as f:
        config = json.load(f)
    with tempfile.TemporaryDirectory(prefix="ty_buck_check") as scratch:
        errors = check(config, Path(scratch))

    with open(args.output, "w", encoding="utf-8") as f:
        json.dump({"errors": errors}, f, indent=2)
    return 0


if __name__ == "__main__":
    sys.exit(main())
