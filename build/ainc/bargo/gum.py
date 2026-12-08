# Copyright (C) 2023 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0

from subprocess import PIPE, Popen


def filter(input: bytes, placeholder="Filter...") -> tuple[list[str], bool]:
    gum_filter = Popen(
        [
            "gum",
            "filter",
            "--no-limit",
            "--height=10",
            f"--placeholder={placeholder} (Press <tab> to multi-select)",
            "--width=0",
            "--select-if-one",
        ],
        stdin=PIPE,
        stdout=PIPE,
    )
    assert gum_filter.stdin
    assert gum_filter.stdout
    with gum_filter.stdin:
        gum_filter.stdin.write(input)
    with gum_filter.stdout:
        out = [line.decode("utf-8").strip() for line in gum_filter.stdout], True
        gum_filter.wait()
        return out
