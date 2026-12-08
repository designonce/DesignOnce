# Copyright (C) 2026 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0

"""A box that writes its size into a file next to the script, through a temporary file there that
it renames, a STEP file of itself, and a log it appends to, then reads its size back from the
first. It also writes a file next to it that it removes, and a temporary file elsewhere, which a
restore leaves where it is."""

import json
import os
import tempfile
from pathlib import Path

size = 3.0
here = Path(__file__).parent
descriptor, temporary = tempfile.mkstemp(dir=here)
with os.fdopen(descriptor, "w") as file:
    file.write(json.dumps({"size": size}))
os.replace(temporary, here / "sidecar.json")
with open(here / "runs.log", "a") as log:
    log.write("ran\n")
(here / "running").write_text("yes")
(here / "running").unlink()
with tempfile.NamedTemporaryFile() as scratch:
    scratch.write(b"scratch")
box = Part.cuboid(json.loads((here / "sidecar.json").read_text())["size"], 1, 1)
export_step_file(box, path=str(here / "box.step"))
show(box, "box")
