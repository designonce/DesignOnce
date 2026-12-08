# Copyright (C) 2026 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0

"""Runs every fixture with build123d on OCCT and writes the targets:
`reference.json` (the measurements) and `reference/<fixture>.step`.

    oss/golf/comparisons/run.sh oss/golf/comparisons/reference.py
"""

import json
import sys
import time
from pathlib import Path

import build123d

from fixtures import FIXTURES
from measure import measure

HERE = Path(__file__).resolve().parent


def main():
    out = {"build123d": build123d.__version__, "fixtures": {}}
    steps = HERE / "reference"
    steps.mkdir(exist_ok=True)
    failed = []
    for name, fixture in FIXTURES.items():
        started = time.perf_counter()
        try:
            part = fixture(build123d)
        except Exception as e:  # noqa: BLE001 - a fixture build123d cannot build is reported
            failed.append(f"{name}: {e}")
            continue
        seconds = time.perf_counter() - started
        result = measure(part)
        result["seconds"] = round(seconds, 4)
        out["fixtures"][name] = result
        build123d.export_step(part, str(steps / f"{name}.step"))
    (HERE / "reference.json").write_text(json.dumps(out, indent=1, sort_keys=True) + "\n")
    print(f"{len(out['fixtures'])} fixtures measured")
    for f in failed:
        print("failed:", f)
    return 1 if failed else 0


if __name__ == "__main__":
    sys.exit(main())
