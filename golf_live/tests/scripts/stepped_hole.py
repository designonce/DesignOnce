# Copyright (C) 2026 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0

"""A block with a stepped blind hole."""

block = Part.cuboid(10, 10, 10)
inner = Part.cylinder(1, 4, at=Location.translation(0, 0, 3))
entry = Part.cylinder(2, 2, at=Location.translation(0, 0, 4))
block.cut_all([inner, entry])
show(block, "drilled")
