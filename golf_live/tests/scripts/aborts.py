# Copyright (C) 2026 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0

import os

box = Part.cuboid(1, 2, 3)
os.write(2, b"the script is about to abort\n")
os.abort()
show(box)
