# Copyright (C) 2026 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0

"""Uses more and more memory, written to so it is really used."""

import time

kept = []
for _ in range(400):
    kept.append(b"x" * (16 << 20))
    time.sleep(0.02)
show(Part.cuboid(1, 2, 3))
