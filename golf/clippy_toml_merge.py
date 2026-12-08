# Copyright (C) 2026 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0

"""Merges clippy.toml files. Usage: clippy_toml_merge.py --output=OUT --file=A --file=B.

Tables merge by key and lists join in file order. For any other value the later file wins.
"""

import argparse
import json
import tomllib


def merge(base, extra):
    if isinstance(base, dict) and isinstance(extra, dict):
        merged = dict(base)
        for key, value in extra.items():
            merged[key] = merge(base[key], value) if key in base else value
        return merged
    if isinstance(base, list) and isinstance(extra, list):
        return base + extra
    return extra


def value_text(value):
    if isinstance(value, bool):
        return "true" if value else "false"
    if isinstance(value, (int, float, str)):
        return json.dumps(value)
    if isinstance(value, list):
        return "[" + ", ".join(value_text(item) for item in value) + "]"
    if isinstance(value, dict):
        pairs = ", ".join(f"{json.dumps(key)} = {value_text(item)}" for key, item in value.items())
        return "{ " + pairs + " }"
    raise TypeError(f"cannot write {value!r} as TOML")


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--output", required=True)
    parser.add_argument("--file", action="append", required=True)
    args = parser.parse_args()
    merged = {}
    for path in args.file:
        with open(path, "rb") as source:
            merged = merge(merged, tomllib.load(source))
    with open(args.output, "w") as out:
        for key, value in merged.items():
            out.write(f"{json.dumps(key)} = {value_text(value)}\n")


main()
