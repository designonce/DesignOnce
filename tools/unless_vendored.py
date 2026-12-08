#!/usr/bin/env python3

# Copyright (C) 2026 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0

"""
USAGE:
`oss/tools/unless_vendored.py PATH COMMAND [ARGS...]`

For `jj fix`, which runs it from the workspace root with the file on stdin: runs COMMAND on stdin,
unless PATH is vendored or generated, in which case stdin is written back unchanged. A file is
vendored or generated when a `.vendored` file lists it or it is tagged `@vendored` or `@generated`,
as `add_copyright_header.py` describes.
"""

import subprocess
import sys
from pathlib import Path

from add_copyright_header import Repo, is_tagged


def run() -> int:
    path, command = Path(sys.argv[1]), sys.argv[2:]
    content = sys.stdin.buffer.read()
    # The prefix only decides which header a file gets, which does not matter here.
    repo = Repo(Path.cwd(), "")
    lines = content.decode(errors="replace").splitlines()
    if repo.is_foreign(path) or is_tagged(lines):
        sys.stdout.buffer.write(content)
        return 0
    return subprocess.run(command, input=content).returncode


if __name__ == "__main__":
    sys.exit(run())
