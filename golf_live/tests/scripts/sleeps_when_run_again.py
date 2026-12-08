# Copyright (C) 2026 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0

"""Runs once; sleeps for ten minutes every later time, while a marker file exists."""

import os
import time
from pathlib import Path

marker = Path(os.environ["GOLF_LIVE_TEST_SLOW_MARKER"])
if marker.exists():
    time.sleep(600)
marker.write_text("ran")
show(Part.cuboid(1, 2, 3), "box")
