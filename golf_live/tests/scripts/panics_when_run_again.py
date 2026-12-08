# Copyright (C) 2026 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0

"""Runs once; every later time raises an exception of the name pyo3 gives a panic in golf's Rust
code, while a marker file exists."""

import os
from pathlib import Path


class PanicException(BaseException):
    pass


marker = Path(os.environ["GOLF_LIVE_TEST_PANIC_MARKER"])
if marker.exists():
    raise PanicException("index out of bounds")
marker.write_text("ran")
show(Part.cuboid(1, 2, 3), "box")
