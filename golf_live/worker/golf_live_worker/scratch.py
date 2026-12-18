# Copyright (C) 2026 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0

"""Publication restrictions for scratch execution, including imported code."""

import contextlib
import os

_active = False


def check(action):
    if _active or os.environ.get("GOLF_SCRATCH") == "1":
        raise ValueError(f"A scratch analysis cannot {action}")


@contextlib.contextmanager
def running():
    global _active
    previous, _active = _active, True
    environment = os.environ.get("GOLF_SCRATCH")
    os.environ["GOLF_SCRATCH"] = "1"
    try:
        yield
    finally:
        _active = previous
        if environment is None:
            os.environ.pop("GOLF_SCRATCH", None)
        else:
            os.environ["GOLF_SCRATCH"] = environment
