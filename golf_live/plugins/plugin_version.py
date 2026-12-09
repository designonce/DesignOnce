# Copyright (C) 2026 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0

"""Raise the design-once plugin's version when its files change.

The organisation's plugin library syncs from this repository when a merged pull request raises a
plugin's version. A change to the plugin's files must raise its version above the version on main:
`--fix` sets it to main's version plus one patch, and `--check` fails instead. Main's copy is the
merge-base of HEAD and origin/main, or the commit in PLUGIN_VERSION_BASE (CI gives a pull request's
base branch). Two pull requests that each change the plugin both write main's version plus one, so
they merge without a conflict. With no main to compare against, as in an export without history,
nothing is checked. `bargo chores` runs both through `[ainc_generators]`.
"""

import argparse
import json
import os
from pathlib import Path
import subprocess
import sys
from collections.abc import Iterable

NAME = "design-once"
MANIFESTS = (".claude-plugin/plugin.json", ".codex-plugin/plugin.json")


def plugin_folder(oss: Path) -> Path:
    return oss / "golf_live" / "plugins" / NAME


def oss_root() -> Path:
    """The `oss` cell's folder: `oss/` in the private repository, the root in the public one."""
    root = Path(subprocess.check_output(["buck2", "root", "--kind", "project"], text=True).strip())
    return root / "oss" if (root / "oss" / "golf_live").is_dir() else root


def content(files: Iterable[tuple[str, bytes]]) -> dict[str, bytes]:
    """Each file's content by its path in the plugin, with the version left out of the manifests."""
    found = {}
    for relative, data in files:
        if relative in MANIFESTS:
            manifest = json.loads(data)
            manifest.pop("version", None)
            data = json.dumps(manifest, sort_keys=True).encode()
        found[relative] = data
    return found


def on_disk(folder: Path) -> dict[str, bytes]:
    return content(
        (path.relative_to(folder).as_posix(), path.read_bytes()) for path in folder.rglob("*") if path.is_file()
    )


def git(folder: Path, *args: str, **kwargs) -> bytes:
    return subprocess.run(["git", "-C", str(folder), *args], check=True, capture_output=True, **kwargs).stdout


def main_commit(folder: Path, base: str | None) -> str | None:
    """The commit holding main's copy of the plugin, or None when there is none to compare against."""
    if base:
        return git(folder, "rev-parse", "--verify", f"{base}^{{commit}}").decode().strip()
    try:
        return git(folder, "merge-base", "HEAD", "origin/main").decode().strip()
    except (OSError, subprocess.CalledProcessError):
        return None


def at_commit(folder: Path, commit: str) -> tuple[dict[str, bytes], str | None]:
    """The plugin's files at `commit`, and the version in its Claude manifest there."""
    listing = git(folder, "ls-tree", "-r", "-z", commit, "--", ".")
    entries = [entry.split(b"\t", 1) for entry in listing.split(b"\0") if entry]
    blobs = [(meta.split()[2].decode(), path.decode()) for meta, path in entries if meta.split()[1] == b"blob"]
    raw = {path: git(folder, "cat-file", "blob", sha) for sha, path in blobs}
    version = json.loads(raw[MANIFESTS[0]]).get("version") if MANIFESTS[0] in raw else None
    return content(raw.items()), version


def version_key(version: str) -> tuple[int, ...]:
    return tuple(int(part) for part in version.split("."))


def bumped(version: str) -> str:
    major, minor, patch = version_key(version)
    return f"{major}.{minor}.{patch + 1}"


def run(oss: Path, fix: bool, base: str | None = None) -> int:
    folder = plugin_folder(oss)
    manifest_path = folder / MANIFESTS[0]
    manifest = json.loads(manifest_path.read_text())
    commit = main_commit(folder, base or os.environ.get("PLUGIN_VERSION_BASE"))
    wanted = manifest["version"]
    if commit is not None:
        main_files, main_version = at_commit(folder, commit)
        if main_version is not None and on_disk(folder) != main_files:
            if version_key(wanted) <= version_key(main_version):
                wanted = bumped(main_version)
    others = [folder / name for name in MANIFESTS[1:] if (folder / name).exists()]
    stale = [path for path in [manifest_path, *others] if json.loads(path.read_text()).get("version") != wanted]
    if not stale:
        return 0
    if not fix:
        print(
            f"The {NAME} plugin changed since main's version: run `bargo chores` to raise its version to "
            f"{wanted}, so the organisation's plugin library syncs it.",
            file=sys.stderr,
        )
        return 1
    for path in stale:
        data = json.loads(path.read_text())
        data["version"] = wanted
        path.write_text(json.dumps(data, indent=2) + "\n")
    return 0


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--check", action="store_true", help="Change nothing; fail if the version is stale.")
    parser.add_argument("--base", help="The commit holding main's copy of the plugin")
    args = parser.parse_args()
    sys.exit(run(oss_root(), fix=not args.check, base=args.base))


if __name__ == "__main__":
    main()
