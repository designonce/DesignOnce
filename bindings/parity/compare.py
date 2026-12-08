# Copyright (C) 2026 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0

"""Compares what parts.py and parts.mjs print, one JSON line per part, error or default: text,
ids, counts and errors exactly, numbers to rounding. The WebAssembly build rounds sines, cosines
and square roots in its own maths library, so the two kernels' numbers differ in the last bits.

    python3 compare.py PYTHON_LINES JAVASCRIPT_LINES
"""

import json
import sys
from pathlib import Path

# How far apart the two may be, relative to the larger of the two and 1.
ROUNDING = 1e-9


def same(a, b, where, failures):
    if isinstance(a, bool) or isinstance(b, bool) or a is None or b is None or isinstance(a, str):
        if a != b:
            failures.append(f"{where}: {a!r} against {b!r}")
    elif isinstance(a, (int, float)) and isinstance(b, (int, float)):
        if abs(a - b) > ROUNDING * max(1.0, abs(a), abs(b)):
            failures.append(f"{where}: {a!r} against {b!r}")
    elif isinstance(a, list) and isinstance(b, list):
        if len(a) != len(b):
            failures.append(f"{where}: {len(a)} items against {len(b)}")
        for i, (x, y) in enumerate(zip(a, b)):
            same(x, y, f"{where}[{i}]", failures)
    elif isinstance(a, dict) and isinstance(b, dict):
        for key in sorted(set(a) | set(b)):
            same(a.get(key), b.get(key), f"{where}.{key}", failures)
    else:
        failures.append(f"{where}: {a!r} against {b!r}")


def main():
    python = [json.loads(line) for line in Path(sys.argv[1]).read_text().splitlines()]
    javascript = [json.loads(line) for line in Path(sys.argv[2]).read_text().splitlines()]
    failures = []
    same(python, javascript, "lines", failures)
    for f in failures:
        print(f, file=sys.stderr)
    print(f"{len(python)} lines compared, {len(failures)} differences")
    sys.exit(1 if failures else 0)


main()
