# Copyright (C) 2026 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0

import importlib.metadata
from pathlib import Path


def wheel_script(dist: str, script: str) -> Path:
    """Path of `script` from the `<dist>-<version>.data/scripts` directory of an extracted wheel.

    `prebuilt_python_library` extracts the whole wheel into the link tree, but nothing installs the
    `.data/scripts` entries onto PATH, so find them next to the package's dist-info.
    """
    distribution = importlib.metadata.distribution(dist)
    path = Path(str(distribution.locate_file(f"{dist}-{distribution.version}.data/scripts/{script}")))
    if not path.is_file():
        raise FileNotFoundError(f"{script} is not in the {dist} wheel at {path}")
    return path
