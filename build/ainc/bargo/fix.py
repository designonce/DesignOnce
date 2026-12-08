# Copyright (C) 2023 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0

from buck2.ainc.bargo.args import Args
from subprocess import PIPE, Popen
from importlib.resources import files
from typing import Any


def apply_suggestions(targets: list[str], clippy: bool) -> bool:
    """Applies the compiler's suggestions (and clippy's, with `clippy`) to the crates in `targets`,
    or to every crate if it is empty. Returns whether bargo_fix succeeded."""
    bargo_fix: Any = files(__package__).joinpath("bargo_fix")
    # check.sh reads each argument that does not start with - as the target set, so its flags are
    # written --flag=value.
    command = (
        ["buck2", "run", "--console=none", "-v0", "oss//build/ainc/tools:check", "--"]
        + targets
        + (["--use-clippy=true"] if clippy else [])
        + ["--json=true", "--no-deps=true"]
    )
    check_json = Popen(command, stdout=PIPE)
    assert check_json.stdout
    with check_json.stdout:
        fix = Popen([bargo_fix], stdin=check_json.stdout)
        fix.wait()
    # check.sh exits 1 when there are warnings, which is when there is something to fix
    check_json.wait()
    return fix.returncode == 0


def cmd_fix(args: Args, targets: list[str]):
    apply_suggestions(targets, args.fix_clippy)
