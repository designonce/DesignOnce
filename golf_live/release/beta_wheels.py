# Copyright (C) 2026 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0

"""Check the exact beta PyPI wheel pair and print its platform build IDs."""

import argparse
from email import policy
from email.parser import BytesParser
import json
from pathlib import Path
import re
import sys
import zipfile

sys.path.insert(0, str(Path(__file__).resolve().parents[2] / "build/ainc/build_defs/python_wheel"))
from wheel import wheel_build_ids


def check(directory: Path, version: str) -> dict[str, str]:
    if not re.fullmatch(r"(0|[1-9]\d*)\.(0|[1-9]\d*)\.(0|[1-9]\d*)\.dev(0|[1-9]\d*)", version):
        raise ValueError("beta version must be a PEP 440 dev version")
    builds = wheel_build_ids(directory, version)
    if any(not re.fullmatch(r"[0-9a-f]{32}", ident) for ident in builds.values()):
        raise ValueError("beta build ids must be 32 lowercase hex digits")
    for path in directory.iterdir():
        with zipfile.ZipFile(path) as archive:
            names = archive.namelist()
            metadata_path = f"design_once-{version}.dist-info/METADATA"
            if names.count(metadata_path) != 1 or names.count("design_once/channel") != 1:
                raise ValueError(f"{path.name}: missing or duplicate metadata or channel")
            metadata = BytesParser(policy=policy.default).parsebytes(archive.read(metadata_path))
            if metadata["Name"] != "design-once" or metadata["Version"] != version:
                raise ValueError(f"{path.name}: wheel metadata differs from planned version")
            if archive.read("design_once/channel").strip() != b"beta":
                raise ValueError(f"{path.name}: wheel channel is not beta")
            if archive.testzip() is not None:
                raise ValueError(f"{path.name}: damaged wheel")
    return builds


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    commands = parser.add_subparsers(required=True)
    command = commands.add_parser("check")
    command.add_argument("directory", type=Path)
    command.add_argument("--version", required=True)
    args = parser.parse_args()
    print(json.dumps(check(args.directory, args.version), separators=(",", ":")))


if __name__ == "__main__":
    main()
