# Copyright (C) 2026 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0

"""Check the exact PyPI wheel pair of a beta or full release and print its platform build IDs."""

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

FINAL = r"(0|[1-9]\d*)\.(0|[1-9]\d*)\.(0|[1-9]\d*)"
VERSIONS = {"beta": FINAL + r"\.dev(0|[1-9]\d*)", "full": FINAL}
# PyPI refuses files above 100 MB unless the project's limit is raised.
MAX_WHEEL_BYTES = 95_000_000


def check(directory: Path, version: str, channel: str) -> dict[str, str]:
    if not re.fullmatch(VERSIONS[channel], version):
        raise ValueError(f"{version} is not a {channel} version")
    builds = wheel_build_ids(directory, version)
    if any(not re.fullmatch(r"[0-9a-f]{32}", ident) for ident in builds.values()):
        raise ValueError("build ids must be 32 lowercase hex digits")
    for path in directory.iterdir():
        if path.stat().st_size > MAX_WHEEL_BYTES:
            raise ValueError(f"{path.name}: exceeds {MAX_WHEEL_BYTES:,} compressed bytes")
        with zipfile.ZipFile(path) as archive:
            names = archive.namelist()
            info = f"design_once-{version}.dist-info"
            if any(names.count(name) != 1 for name in (f"{info}/METADATA", f"{info}/WHEEL", "design_once/channel")):
                raise ValueError(f"{path.name}: missing or duplicate metadata or channel")
            metadata = BytesParser(policy=policy.default).parsebytes(archive.read(f"{info}/METADATA"))
            if (metadata["Name"], metadata["Version"], metadata["Requires-Python"]) != (
                "design-once",
                version,
                ">=3.11",
            ):
                raise ValueError(f"{path.name}: wheel metadata differs from the release")
            if metadata.get_all("Requires-Dist", []):
                raise ValueError(f"{path.name}: unexpected dependency")
            wheel = BytesParser(policy=policy.default).parsebytes(archive.read(f"{info}/WHEEL"))
            if wheel.get_all("Tag") != [path.name.removeprefix(f"design_once-{version}-").removesuffix(".whl")]:
                raise ValueError(f"{path.name}: wheel tag differs from its file name")
            if archive.read("design_once/channel").strip() != channel.encode():
                raise ValueError(f"{path.name}: wheel channel is not {channel}")
            # The wheel's pages load Cinema JS and golf_js from npm at the same version.
            if "design_once/live/runtime.json" not in names:
                raise ValueError(f"{path.name}: does not load its runtime from npm")
            if archive.testzip() is not None:
                raise ValueError(f"{path.name}: damaged wheel")
    return builds


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    commands = parser.add_subparsers(required=True)
    command = commands.add_parser("check")
    command.add_argument("directory", type=Path)
    command.add_argument("--version", required=True)
    command.add_argument("--channel", choices=sorted(VERSIONS), required=True)
    args = parser.parse_args()
    print(json.dumps(check(args.directory, args.version, args.channel), separators=(",", ":")))


if __name__ == "__main__":
    main()
