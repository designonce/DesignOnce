# Copyright (C) 2026 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0

"""Check staged npm packages and, when available, the exact npm pack file list."""

import argparse
import json
from pathlib import Path
import re
import shutil
import subprocess

from stage_npm import KERNEL, VIEWER, package_files

VERSION = re.compile(r"(?:0|[1-9]\d*)\.(?:0|[1-9]\d*)\.(?:0|[1-9]\d*)(?:-dev\.(?:0|[1-9]\d*))?")
MAX_PACKAGE = 150_000_000  # jsDelivr's documented npm package limit
MAX_FILE = 100_000_000  # Conservative local policy, not a claimed npm CDN per-file limit.
WARN_PACKAGE = 100_000_000


def check(root: Path, pack: bool = True) -> str:
    if {p.name for p in root.iterdir()} != {"golf-js", "cinema-js"}:
        raise ValueError("expected only golf-js and cinema-js directories")
    versions = set()
    lines = []
    for name, runtime in (("golf-js", KERNEL), ("cinema-js", VIEWER)):
        directory = root / name
        if not directory.is_dir() or directory.is_symlink():
            raise ValueError(f"invalid package directory: {directory}")
        manifest = json.loads((directory / "package.json").read_text())
        version = manifest.get("version")
        if not isinstance(version, str) or not VERSION.fullmatch(version):
            raise ValueError(f"invalid npm version: {version}")
        versions.add(version)
        files = {*package_files(name), "README.md"}
        if name == "golf-js" and (directory / "golf_js.d.ts").is_file():
            files.add("golf_js.d.ts")
        expected = files | {"package.json"}
        actual = {p.relative_to(directory).as_posix() for p in directory.rglob("*")}
        if actual != expected or any(p.is_symlink() or not p.is_file() for p in directory.iterdir()):
            raise ValueError(f"{name}: missing {expected - actual}; extra {actual - expected}; links are forbidden")
        if manifest.get("name") != f"@design-once/{name}" or manifest.get("license") != "MIT OR Apache-2.0":
            raise ValueError(f"{name}: incorrect name or license")
        if not manifest.get("description") or manifest.get("type") != "module" or not manifest.get("homepage"):
            raise ValueError(f"{name}: missing description, homepage or module type")
        repo = manifest.get("repository")
        if repo != {
            "type": "git",
            "url": "git+https://github.com/designonce/DesignOnce.git",  # @oss-enable
            "directory": "cinema_js" if name == "cinema-js" else "bindings/wasm/golf_js",  # @oss-enable
        }:
            raise ValueError(f"{name}: invalid repository")
        entry = "cinema.js" if name == "cinema-js" else "golf_js.js"
        exports = {
            ".": {"import": f"./{entry}", **({"types": "./golf_js.d.ts"} if "golf_js.d.ts" in files else {})},
            **{f"./{file}": f"./{file}" for file in runtime},
        }
        if manifest.get("exports") != exports or any(
            manifest.get(field) != f"./{entry}" for field in ("module", "main", "jsdelivr", "unpkg")
        ):
            raise ValueError(f"{name}: invalid entry points")
        if manifest.get("types") != ("./golf_js.d.ts" if "golf_js.d.ts" in files else None):
            raise ValueError(f"{name}: invalid types")
        if set(manifest.get("files", [])) != files or len(manifest["files"]) != len(files):
            raise ValueError(f"{name}: incorrect files allowlist")
        if manifest.get("publishConfig") != {"access": "public"}:
            raise ValueError(f"{name}: invalid publishConfig")
        if "scripts" in manifest or "prepublish" in manifest or "postpublish" in manifest:
            raise ValueError(f"{name}: lifecycle scripts are forbidden")
        sizes = {file: (directory / file).stat().st_size for file in expected}
        if any(size == 0 or size > MAX_FILE for size in sizes.values()):
            raise ValueError(f"{name}: empty file or file exceeds {MAX_FILE} bytes: {sizes}")
        total = sum(sizes.values())
        if total > MAX_PACKAGE:
            raise ValueError(f"{name}: {total} bytes exceeds jsDelivr's {MAX_PACKAGE} byte limit")
        lines.append(f"{name}: {total} bytes" + (" (warning: near jsDelivr limit)" if total > WARN_PACKAGE else ""))
        lines.extend(f"  {file}: {size} bytes" for file, size in sorted(sizes.items()))
        if pack and shutil.which("npm"):
            result = json.loads(
                subprocess.check_output(
                    ["npm", "pack", "--dry-run", "--json", "--ignore-scripts"], cwd=directory, text=True
                )
            )
            packed = {file["path"].removeprefix("package/") for file in result[0]["files"]}
            if packed != expected or len(result[0]["files"]) != len(expected):
                raise ValueError(f"{name}: npm pack differs: missing {expected - packed}; extra {packed - expected}")
            if result[0]["size"] > MAX_PACKAGE:
                raise ValueError(f"{name}: npm archive exceeds jsDelivr limit")
            lines.append(f"  npm pack: {result[0]['size']} bytes")
        elif pack:
            lines.append(
                "  npm not installed: skipped npm pack --dry-run; CI publish job needs Node.js and npm >=11.21.0"
            )
    if len(versions) != 1:
        raise ValueError(f"package versions disagree: {versions}")
    report = "\n".join(lines)
    print(report)
    return report


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("root", type=Path)
    args = parser.parse_args()
    check(args.root)


if __name__ == "__main__":
    main()
