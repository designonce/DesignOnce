# Copyright (C) 2026 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0

import os

for i in range(20000):
    print(f"line {i} of what the script prints")
os.write(1, b"straight to file descriptor 1\n")
show(Part.cuboid(1, 2, 3))
