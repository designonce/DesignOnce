# Copyright (C) 2026 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0

"""Makes a folder where its version's meta.json would be written, so recording it fails."""

from pathlib import Path

version = max(Path(__file__).parent.glob("golf_out/v0002_*"))
(version / "meta.json").mkdir()
show(Part.cuboid(1, 2, 3))
