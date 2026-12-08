# Copyright (C) 2025 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0

from buck2.ainc.bargo.args import Args
import sys
import os
import shutil

ENV_PASSTHROUGH: dict[str, str | None] = {
    # "variable name": (default value if any),
    #
    "RUST_LOG": None,
    "RUST_BACKTRACE": None,
    "STEP_REDUCE_TEST_SNAPSHOT": None,
    "FOG_LEVEL": "off",
}


def cmd_test(_: Args, targets: list[str]):
    buck2 = shutil.which("buck2")
    assert buck2, "buck2 not found in PATH"

    rest = []
    if "--" in targets:
        index = targets.index("--")
        targets, rest = targets[:index], targets[index + 1 :]

    # we just reuse the fix_targets arg
    if not targets:
        targets = ["..."]

    env = os.environ.copy()
    argv = ["buck2", "test"] + targets + ["--"]
    for key, default in ENV_PASSTHROUGH.items():
        got = env.get(key, default)
        if got is not None:
            argv.append(f"--env={key}={got}")
    if rest:
        argv.append("--test-arg")
        argv.extend(rest)
    print("+", " ".join(argv), file=sys.stderr)
    os.execv(buck2, argv)
