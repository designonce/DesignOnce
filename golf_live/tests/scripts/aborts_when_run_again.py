# Copyright (C) 2026 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0

"""Runs once; aborts the process every later time, while a marker file next to it exists."""

import os
from pathlib import Path

marker = Path(os.environ["GOLF_LIVE_TEST_MARKER"])
if marker.exists():
    os.abort()
marker.write_text("ran")
show(Part.cuboid(1, 2, 3), "box")
