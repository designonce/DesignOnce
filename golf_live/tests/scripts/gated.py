# Copyright (C) 2026 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0

from pathlib import Path
import time

gate = ""
directory = Path(gate)
(directory / "started").touch()
deadline = time.monotonic() + 120
while not (directory / "release").exists():
    if time.monotonic() >= deadline:
        raise TimeoutError("test controller did not release the worker within 120 seconds")
    time.sleep(0.01)
show(Part.cuboid(1, 2, 3), "box")
