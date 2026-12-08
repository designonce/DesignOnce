# Copyright (C) 2026 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0

"""Gives another part every run: its size comes from an unseeded random number."""

import random

size = 10 + random.random()
show(Part.cuboid(size, size, size), "box")
