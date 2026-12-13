# Copyright (C) 2026 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0

"""The build golf-live reserved for this process, which golf_py makes its parts in."""

import os


def install_part_build():
    """Sets golf_py's build from GOLF_PART_BUILD, where golf-live gave one. Call it before any part
    is made, so before a project's code is imported."""
    build = os.environ.get("GOLF_PART_BUILD")
    if build is not None:
        import golf_py

        golf_py._install_part_build(build)
