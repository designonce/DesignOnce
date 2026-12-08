# Copyright (C) 2026 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0

"""A box whose size is in a file next to the script."""

from pathlib import Path

size = float(Path(__file__).with_name("size.txt").read_text())
show(Part.cuboid(size, size, size), "box")
