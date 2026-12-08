# Copyright (C) 2026 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0

"""Writes golf's `build-id`: a hash of what a distribution ships that the live process and the worker
must agree on, so two builds with the same release version can be told apart.

    build_id.py --out FILE --executable EXE --extension EXT --worker DIR --protocol FILE

The id is the first 32 hex digits of a SHA-256 of the executable as shipped, the native extension,
the worker's Python sources by their paths under DIR, and the protocol version.
"""

import argparse
import hashlib
from pathlib import Path
import re

# Hex digits kept: 128 bits.
LENGTH = 32
# The file every worker has, so an empty or wrong folder is refused.
WORKER_MAIN = "golf_live_worker/__main__.py"


def worker_sources(folder: Path) -> dict[str, bytes]:
    """The worker's `.py` files under `folder`, by their paths there. Bytecode and other files are
    left out."""
    return {path.relative_to(folder).as_posix(): path.read_bytes() for path in folder.rglob("*.py") if path.is_file()}


def build_id(executable: bytes, extension: bytes, worker: dict[str, bytes], protocol: str) -> str:
    if WORKER_MAIN not in worker:
        raise ValueError(f"the worker's sources have no {WORKER_MAIN}")
    digest = hashlib.sha256()

    def add(name: str, data: bytes) -> None:
        # Each part is named and sized, so moving bytes from one part to the next changes the id.
        digest.update(f"{name}\0{len(data)}\0".encode())
        digest.update(data)

    add("executable", executable)
    add("extension", extension)
    for name in sorted(worker):
        add("worker/" + name, worker[name])
    add("protocol", protocol.strip().encode())
    return digest.hexdigest()[:LENGTH]


def main() -> None:
    parser = argparse.ArgumentParser(prog="build_id")
    parser.add_argument("--out", type=Path, required=True)
    parser.add_argument("--executable", type=Path, required=True)
    parser.add_argument("--extension", type=Path, required=True)
    parser.add_argument("--worker", type=Path, required=True, help="the folder that holds golf_live_worker")
    parser.add_argument("--bootstrap", type=Path, help="shared project launcher sources, by installed path")
    parser.add_argument("--protocol", type=Path, required=True, help="the protocol version's file")
    parser.add_argument("--channel", default="dev", help="full, nightly, branch-<name>, or dev")
    args = parser.parse_args()
    if not (args.channel in ("full", "nightly", "dev") or re.fullmatch(r"branch-[A-Za-z0-9._-]+", args.channel)):
        parser.error("invalid release channel")
    ident = build_id(
        args.executable.read_bytes(),
        args.extension.read_bytes(),
        worker_sources(args.worker) | (worker_sources(args.bootstrap) if args.bootstrap else {}),
        args.protocol.read_text(),
    )
    args.out.parent.mkdir(parents=True, exist_ok=True)
    args.out.write_text(ident + "\n")
    args.out.with_name("channel").write_text(args.channel + "\n")


if __name__ == "__main__":
    main()
