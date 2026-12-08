# Copyright (C) 2023 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0

from collections import defaultdict
import sys
import json
from subprocess import Popen, PIPE
from typing import Optional
import typing

from buck2.ainc.bargo.tty import perror, bcolors, isatty
from buck2.ainc.bargo import cells


def gum_confirm(msg: str) -> bool:
    cmd = Popen(["gum", "confirm", msg])
    cmd.wait()
    return cmd.returncode == 0


def format_arg(arg: str) -> str:
    if " " in arg or "$" in arg:
        return f"'{arg}'"
    return arg


def format_cmd(cmd: list[str]):
    return " ".join([format_arg(arg) for arg in cmd])


class FixDepsState:
    # global
    added: defaultdict[str, set[str]]

    # current package state
    cell: Optional[str]
    package: Optional[str] = None
    target_name: Optional[str] = None
    to_remove: dict[str, str]
    unresolved: set[str] = set()
    errors: list[str] = []
    skip: bool = False

    def __init__(self):
        self.added = defaultdict(lambda: set())
        self.reset_current_package()

    def reset_current_package(self):
        self.cell = None
        self.package = None
        self.target_name = None
        self.to_remove = {}
        self.unresolved = set()
        self.errors = []
        self.skip = False

    def is_main_lib(self):
        return self.target_name and not self.not_main_lib()

    def is_unittest(self):
        return self.target_name and self.target_name.endswith("-unittest")

    def is_test(self):
        return self.target_name and self.target_name.startswith("test-")

    def is_bin(self):
        return self.target_name and self.target_name.startswith("bin-")

    def is_bench(self):
        return self.target_name and self.target_name.startswith("bench-")

    def is_example(self):
        return self.target_name and self.target_name.startswith("example-")

    def not_main_lib(self):
        return (
            not self.target_name
            or self.is_unittest()
            or self.target_name.startswith("test-")
            or self.target_name.startswith("example-")
            or self.target_name.startswith("bin-")
        )

    def do_remove(self):
        if self.package and self.target_name and not self.skip:
            target = f"{self.cell if self.cell != 'root' else ''}//{self.package}:{self.target_name}"
            print(f"Checking: {target}")
            if self.to_remove:
                to_remove = sorted(self.to_remove.values())
                cmd = [
                    "bargo",
                    "remove",
                    "--no-fetch",
                    "-p",
                    # self.package is relative to its cell; bargo -p takes a folder
                    str((cells.cells()[self.cell] / self.package).relative_to(cells.project_root())),
                    "--target",
                    target,
                    "--all",
                    "-i",
                    "-q",
                    "|".join([f"^{name}$" for name in to_remove]),
                ]
                if self.is_unittest():
                    cmd = cmd + ["--dev"]
                elif self.is_bin() or self.is_example() or self.is_test() or self.is_bench():
                    cmd = cmd + ["--bin"]

                print(format_cmd(cmd), file=sys.stderr)
                Popen(cmd).wait()
                # _redprint(f"Build otherwise failed, not due to unused deps: //{self.package}:{self.target_name}")
            unresolved_ = sorted([ur for ur in self.unresolved if ur not in self.added[self.package]])
            if unresolved_:
                ur = ", ".join(unresolved_)
                perror(f"Hint: had an unresolved import for: {ur}")
                query = "|".join([f":{name}$" for name in unresolved_])
                cmd = [
                    "bargo",
                    "add",
                    "-p",
                    self.package,
                    "-iq",
                    query,
                    "--all",
                    "--target",
                    target,
                ]
                if self.is_unittest():
                    cmd = cmd + ["--dev"]
                elif self.is_bin() or self.is_example() or self.is_test() or self.is_bench():
                    cmd = cmd + ["--bin"]
                perror("...   You may like to run:")
                perror(f"...   {format_cmd(cmd)}")
                if isatty and gum_confirm("Run this command now?"):
                    Popen(cmd + ["--no-fetch"]).wait()
                    d = self.added[self.package]
                    d.update(self.unresolved)
            for e in self.errors:
                color = bcolors.FAIL
                if e.startswith("warning"):
                    color = bcolors.WARNING
                perror(f"    {e}", color=color)
            print()

        self.reset_current_package()


def run_buck2_check(maybe_target_expr: list[str]):
    args = ["buck2", "run", "check", "--"] + (maybe_target_expr or ["//..."]) + ["--json", "true"]
    check_txt = Popen(args, stdout=PIPE)
    assert check_txt.stdout
    with check_txt.stdout as stdout:
        process_rustc_txt_output(stdout)
    check_txt.wait()


def process_rustc_txt_output(stream: typing.IO[bytes]):
    seen = set()
    state = FixDepsState()

    with stream:
        for line in stream:
            line = line.decode("utf-8")
            msg = json.loads(line)
            if not msg:
                continue
            rendered = msg["rendered"]
            assert isinstance(rendered, str), rendered

            # this is a custom message type that oss//build/ainc/tools:check (check.sh) writes
            if msg["$message_type"] == "buck_target":
                state.do_remove()
                buck_target: str = msg["message"]
                assert isinstance(buck_target, str), buck_target

                state.cell, _, rest = buck_target.partition("//")
                state.package, _, state.target_name = rest.partition(":")
                # for rust macro crates
                state.target_name = state.target_name.removeprefix("_")

            # this is a custom message type written by buck's rustc_action.py,
            # if rust_toolchain(report_unused_deps = True)
            #
            elif msg["$message_type"] == "unused_extern":
                buck_target: str = msg["buck_target"]
                assert isinstance(buck_target, str), buck_target
                unused_deps = msg["unused_deps"]
                assert isinstance(unused_deps, dict), unused_deps

                if buck_target in seen:
                    state.skip = True
                    continue
                seen.add(buck_target)
                state.to_remove = unused_deps

            # standard rustc stuff
            elif msg["$message_type"] == "diagnostic":
                if (
                    "level" in msg
                    and "code" in msg
                    and msg["code"]
                    and msg["level"] == "error"
                    and "code" in msg["code"]
                ):
                    level = msg["level"]
                    message = msg["message"]
                    code = msg["code"]["code"]
                    if code == "E0432" and "unresolved import" in message:
                        _, sep, m = message.partition("unresolved import `")
                        if sep:
                            a = m.removesuffix("`")
                            cname = a.split("::")[0]
                            state.unresolved.add(cname)
                            if "_" in cname:
                                state.unresolved.add(cname.replace("_", "-"))
                    elif code == "E0433" and "use of undeclared crate or module":
                        _, sep, m = message.partition("use of undeclared crate or module `")
                        if sep:
                            a = m.removesuffix("`")
                            cname = a.split("::")[0]
                            state.unresolved.add(cname)
                            if "_" in cname:
                                state.unresolved.add(cname.replace("_", "-"))
                    state.errors.append(f"{level}[{code}]: {message}")
                elif "level" in msg and "message" in msg:
                    level = msg["level"]
                    if level in ["warning", "error"]:
                        message = msg["message"]
                        state.errors.append(f"{level}: {message}")

        state.do_remove()


# normally we run this from the bargo fix-deps subcommand, but just in case?
if __name__ == "__main__":
    run_buck2_check(sys.argv[1:])
