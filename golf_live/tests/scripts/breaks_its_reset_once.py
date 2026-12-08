# Copyright (C) 2026 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0

"""A box. It counts its runs in the file GOLF_TEST_BREAK_MARKER names, and on run number
GOLF_TEST_BREAK_RUN (1 where it is not set) leaves `os.chdir` unusable, so the worker cannot put its
folder back."""

import os
from pathlib import Path

marker = Path(os.environ["GOLF_TEST_BREAK_MARKER"])
run = int(marker.read_text()) + 1 if marker.exists() else 1
marker.write_text(str(run))
if run == int(os.environ.get("GOLF_TEST_BREAK_RUN", "1")):
    os.chdir = None
show(Part.cuboid(1, 2, 3), "box")
