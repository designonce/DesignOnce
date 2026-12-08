# Copyright (C) 2026 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0

"""A box 10 long, one longer for each level of Python's optimisation, which it reads at start."""

import sys

show(Part.cuboid(10 + sys.flags.optimize, 5, 2), "box")
