# Copyright (C) 2026 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0

"""Two boxes that do not touch, shown as one part that should be one solid."""

apart = Part.cuboid(10, 10, 10)
apart.fuse(Part.cuboid(10, 10, 10, at=Location.translation(30, 0, 0)))
show(apart, "apart", solids=1)
