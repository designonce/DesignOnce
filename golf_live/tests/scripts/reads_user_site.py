# Copyright (C) 2026 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0

"""A box 10 long where Python's folder for user packages, found when Python starts, is under HOME,
and 20 long where it is not."""

import os
import site

show(Part.cuboid(10 if site.getuserbase().startswith(os.environ["HOME"]) else 20, 5, 2), "box")
