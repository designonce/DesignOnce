# Copyright (C) 2026 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0

"""A base and a post on it, as two parts in one group."""

height = 20.0

base = Part.cuboid(30, 30, 4)
post = Part.cylinder(4, height, at=Location.translation(0, 0, 2 + height / 2))
show(base, "base", colour=(0.3, 0.3, 0.35), group="stand")
show(post, "post", colour=(0.9, 0.5, 0.1), group="stand")
