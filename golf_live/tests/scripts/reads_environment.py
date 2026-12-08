# Copyright (C) 2026 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0

"""A box as wide as GOLF_TEST_WIDTH says, 10 where it is not set."""

import os

show(Part.cuboid(float(os.environ.get("GOLF_TEST_WIDTH", "10")), 5, 2), "box")
