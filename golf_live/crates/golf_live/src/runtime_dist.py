# Copyright (C) 2026 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0

"""Stage distribution page assets and record the exact omitted npm runtime bytes."""

import argparse
import hashlib
import json
from pathlib import Path
import shutil
import sys

from npm_version import codex_version

NPM_FILES = (
    "cinema.js",
    "worker.js",
    "golf_js.js",
    "golf_js_bg.wasm",
    "golf_js_wasm.js",
    "LICENSE-three.txt",
    "LICENSE-golf-MIT.txt",
    "LICENSE-golf-APACHE.txt",
)


def stage(assets: Path, out: Path, version: str, channel: str) -> None:
    shutil.copytree(assets, out, dirs_exist_ok=True)
    if channel not in {"full", "nightly"}:
        return
    npm = codex_version(version)
    if (channel == "full" and "-" in npm) or (channel == "nightly" and "-dev." not in npm):
        raise ValueError(f"Invalid release channel/version pair: {channel} {version}")
    hashes = {name: hashlib.sha256((assets / name).read_bytes()).hexdigest() for name in NPM_FILES}
    (out / "runtime.json").write_text(json.dumps({"version": npm, "sha256": hashes}, indent=2) + "\n")
    for name in NPM_FILES:
        (out / name).unlink()


def version_examples() -> list[list[str | None]]:
    examples = []
    for source in [
        "1.2.3",
        "0.0.0.dev1796603178",
        "1.2.3a1",
        "1.2.3b0",
        "1.2.3rc2",
        "01.2.3",
        "1.2.3.dev01",
        "1.2",
        "1.2.3-dev.1",
        "1.2.3\n",
        "1.2.3';",
    ]:
        try:
            expected = codex_version(source)
        except SystemExit:
            expected = None
        examples.append([source, expected])
    return examples


if __name__ == "__main__":
    if sys.argv[1:] == ["--version-examples"]:
        print(json.dumps(version_examples()))
        sys.exit(0)
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("assets", type=Path)
    parser.add_argument("out", type=Path)
    parser.add_argument("version")
    parser.add_argument("channel")
    args = parser.parse_args()
    stage(args.assets, args.out, args.version, args.channel)
