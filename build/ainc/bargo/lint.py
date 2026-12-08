# Copyright (C) 2026 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0

"""Repository checks shared by `bargo lint` and `bargo chores`."""

import shlex
import subprocess

from buck2.ainc.bargo import cells, tty


def checks() -> dict[str, list[str]]:
    return {name: shlex.split(command) for name, command in cells.config_section("ainc_lints").items()}


def run(names: list[str]) -> bool:
    commands = checks()
    if not commands:
        tty.perror("No repository lint checks registered in [ainc_lints].")
        return False
    unknown = set(names) - commands.keys()
    if unknown:
        tty.perror(f"Unknown lint checks: {', '.join(sorted(unknown))}")
        tty.perror(f"Available checks: {', '.join(commands)}")
        return False
    results = []
    for name, command in commands.items():
        if names and name not in names:
            continue
        tty.perror(f"\n==> {name}", color=tty.bcolors.BOLD)
        passed = subprocess.run(command, cwd=cells.project_root()).returncode == 0
        results.append((name, passed))
    tty.perror("\n==> lint summary", color=tty.bcolors.BOLD)
    for name, passed in results:
        tty.perror(f"  {'ok' if passed else 'FAILED':<7} {name}")
    return all(passed for _, passed in results)
