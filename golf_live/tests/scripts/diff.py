# Copyright (C) 2026 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0

"""Two versions of a plate with a post and a hole, and the diff between them."""


def build_model(length=5, radius=3):
    """A 50 by 50 by 4 plate with a post `length` high and `radius` round on top, and a hole of
    `radius` through it."""
    plate = Part.cuboid(50, 50, 4)
    post = Part.cylinder(radius, length, at=Location.translation(-12, 0, 2 + length / 2))
    plate.fuse(post)
    plate.hole([Location.translation(12, 0, 2)], radius)
    return plate


a = build_model(length=5)
b = build_model(length=5, radius=10)
show(diff(a, b))
