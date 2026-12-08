# Copyright (C) 2026 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0

"""Raise the design-once plugin's version when its files change.

The organisation's plugin library syncs from this repository when a merged pull request raises a
plugin's version. `--fix` raises the patch number in `plugin.json` whenever the plugin's files
differ from the hash in `design-once.lock.json`, and records the new hash; `--check` fails instead.
`bargo chores` runs both through `[ainc_generators]`.
"""

import argparse
import hashlib
import json
from pathlib import Path
import subprocess
import sys

NAME = "design-once"


def plugin_folder(oss: Path) -> Path:
    return oss / "golf_live" / "plugins" / NAME


def oss_root() -> Path:
    """The `oss` cell's folder: `oss/` in the private repository, the root in the public one."""
    root = Path(subprocess.check_output(["buck2", "root", "--kind", "project"], text=True).strip())
    return root / "oss" if (root / "oss" / "golf_live").is_dir() else root


def content_hash(folder: Path) -> str:
    """SHA-256 of every file's path and content, with the version left out of the manifests."""
    digest = hashlib.sha256()
    for path in sorted(p for p in folder.rglob("*") if p.is_file()):
        relative = path.relative_to(folder).as_posix()
        data = path.read_bytes()
        if relative in MANIFESTS:
            manifest = json.loads(data)
            manifest.pop("version", None)
            data = json.dumps(manifest, sort_keys=True).encode()
        digest.update(relative.encode() + b"\0" + data + b"\0")
    return digest.hexdigest()


MANIFESTS = (".claude-plugin/plugin.json", ".codex-plugin/plugin.json")


def bumped(version: str) -> str:
    major, minor, patch = (int(part) for part in version.split("."))
    return f"{major}.{minor}.{patch + 1}"


def run(oss: Path, fix: bool) -> int:
    folder = plugin_folder(oss)
    lock = folder.parent / f"{NAME}.lock.json"
    manifest_path = folder / ".claude-plugin" / "plugin.json"
    manifest = json.loads(manifest_path.read_text())
    recorded = json.loads(lock.read_text()) if lock.exists() else {}
    current = content_hash(folder)
    others = [folder / name for name in MANIFESTS[1:] if (folder / name).exists()]
    in_step = all(json.loads(p.read_text()).get("version") == manifest["version"] for p in others)
    if recorded.get("sha256") == current and recorded.get("version") == manifest["version"] and in_step:
        return 0
    if not fix:
        print(
            f"The {NAME} plugin changed since version {manifest['version']}: run `bargo chores` to raise its "
            f"version, so the organisation's plugin library syncs it.",
            file=sys.stderr,
        )
        return 1
    if recorded.get("sha256") != current:
        manifest["version"] = bumped(recorded.get("version", manifest["version"]))
        manifest_path.write_text(json.dumps(manifest, indent=2) + "\n")
    for path in others:
        other = json.loads(path.read_text())
        if other.get("version") != manifest["version"]:
            other["version"] = manifest["version"]
            path.write_text(json.dumps(other, indent=2) + "\n")
    lock.write_text(json.dumps({"version": manifest["version"], "sha256": current}, indent=2) + "\n")
    return 0


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--check", action="store_true", help="Change nothing; fail if the version is stale.")
    args = parser.parse_args()
    sys.exit(run(oss_root(), fix=not args.check))


if __name__ == "__main__":
    main()
