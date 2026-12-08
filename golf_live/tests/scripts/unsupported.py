# Copyright (C) 2026 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0

box = Part.cuboid(1, 2, 3)
box.remove_faces(box.faces()[0])
show(box)
