# Copyright (C) 2026 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0

"""A plate with a hole at each corner."""

length = 40.0
width = 30
thickness = 5.0
holes = True
name = "plate"
offset = -2.5

plate = Part.cuboid(length, width, thickness)
if holes:
    corners = [Location.translation(x, y, thickness / 2) for x in (-12, 12) for y in (-8, 8)]
    plate.hole(corners, 2.0)
show(plate, name)
print(f"made {name}")
