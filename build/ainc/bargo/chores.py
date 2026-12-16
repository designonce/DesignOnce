# Copyright (C) 2026 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0

"""
`bargo chores`: everything CI checks apart from building and running tests, in one command.

    bargo chores --check   reports problems and changes nothing
    bargo chores           also fixes the problems that have only one fix: copyright headers,
                           formatting, safe ruff fixes, generated files (each crate's Cargo.toml, the
                           third-party sets, and the generators in [ainc_generators])
    bargo chores --fix     also applies every compiler, clippy and ruff suggestion. Some of these can
                           change what the code does, so read the diff.

Every chore runs, even after one fails. The command exits 1 if any chore failed or, with --check,
found something to fix.
"""

import enum
import hashlib
import os
import shlex
import subprocess
import sys
from pathlib import Path
from typing import Callable, NamedTuple, Optional

from buck2.ainc.bargo import cells, lint, tty
from buck2.ainc.bargo.fix import apply_suggestions


class Level(enum.IntEnum):
    CHECK = 0
    # the default: fixes with only one possible result
    SAFE = 1
    FIX = 2


class StepResult(NamedTuple):
    passed: bool
    # Diagnostics to repeat in the final summary, after the other chores have run.
    output: str = ""


# A step can include diagnostics for the summary as well as its pass/fail status.
Step = Callable[[Level], bool | StepResult]


class Chore(NamedTuple):
    name: str
    # Reports problems without changing any file. None: the chore only fixes.
    check: Optional[Step]
    # Fixes what it can, and fails if anything is left. None: the chore only checks.
    fix: Optional[Step] = None
    # The lowest level at which `fix` runs instead of `check`.
    fix_level: Level = Level.SAFE


def header_tool() -> Optional[Path]:
    """The copyright header tool, in the tools/ folder of the open-source code."""
    tool = cells.oss_root() / "tools" / "add_copyright_header.py"
    return tool if tool.is_file() else None


def command(*argv: str) -> Step:
    """A step that runs `argv` from the project root and passes if it exits 0."""

    def step(_: Level) -> bool:
        return subprocess.run(argv, cwd=cells.project_root()).returncode == 0

    return step


def dirty_files(root: Path, pathspec: list[str]) -> list[str]:
    """The files under `pathspec` that differ from git's index or are untracked, relative to
    `root`."""
    out = subprocess.run(
        ["git", "status", "--porcelain=v1", "-z", "--untracked-files=all", "--no-renames", "--", *pathspec],
        cwd=root,
        capture_output=True,
        check=True,
    ).stdout
    # each entry is "XY path"
    return [entry[3:].decode() for entry in out.split(b"\0") if entry]


def read(path: Path) -> Optional[bytes]:
    return path.read_bytes() if path.is_file() else None


def digests(root: Path, paths: list[str]) -> dict[str, Optional[bytes]]:
    """A hash of each file's content, or None for a file that does not exist."""
    return {path: None if (data := read(root / path)) is None else hashlib.sha256(data).digest() for path in paths}


# A file that is not in a `digests` result is the same as in git's index.
CLEAN = b"clean"


def changed_files(before: dict[str, Optional[bytes]], after: dict[str, Optional[bytes]]) -> list[str]:
    return sorted(path for path in before.keys() | after.keys() if before.get(path, CLEAN) != after.get(path, CLEAN))


def run_and_undo(root: Path, run: Callable[[], bool], pathspec: list[str]) -> tuple[bool, list[str]]:
    """Calls `run`, then puts back each file under `pathspec` that it changed. Returns what `run`
    returned, and the files it changed."""
    saved = {path: read(root / path) for path in dirty_files(root, pathspec)}
    before = {path: None if data is None else hashlib.sha256(data).digest() for path, data in saved.items()}
    changed: list[str] = []
    try:
        passed = run()
    finally:
        changed = changed_files(before, digests(root, dirty_files(root, pathspec)))
        # A changed file that was dirty before gets its saved content back. One that was clean
        # before is either in git's index, which has its old content, or did not exist.
        for path in changed:
            if path in saved:
                data = saved[path]
                if data is None:
                    (root / path).unlink(missing_ok=True)
                else:
                    (root / path).write_bytes(data)
        clean = [path for path in changed if path not in saved]
        if clean:
            tracked = subprocess.run(
                ["git", "--literal-pathspecs", "ls-files", "-z", "--", *clean],
                cwd=root,
                capture_output=True,
                check=True,
            ).stdout
            tracked_paths = [path.decode() for path in tracked.split(b"\0") if path]
            if tracked_paths:
                subprocess.run(
                    ["git", "--literal-pathspecs", "restore", "--worktree", "--", *tracked_paths], cwd=root, check=True
                )
            for path in set(clean) - set(tracked_paths):
                (root / path).unlink(missing_ok=True)
    return passed, changed


# The files that regenerating Cargo.toml files and the third-party sets can write, in either repo.
GENERATED = [":(glob)**/Cargo.toml", ":(glob)**/Cargo.lock", ":(glob)**/third_party/rust/**"]


PR_SKIP_FLAGS = {
    "binding_declarations": "BARGO_CI_SKIP_BINDING_DECLARATIONS",
    "generated files": "BARGO_CI_SKIP_CARGO_SYNC",
    "plugin_marketplaces": "BARGO_CI_SKIP_PLUGIN_MARKETPLACES",
}


def sync(level: Level) -> bool:
    """Regenerates each crate's Cargo.toml and the third-party sets. With --check, reports the files
    that were out of date and puts them back."""
    root = cells.project_root()
    commands = [
        ["buck2", "run", "--console=none", "-v0", "oss//build/ainc/bargo:bargo", "--", "gen", "-r", "--no-fetch"],
        ["reindeer", "buckify"],
    ]
    # A repo with more than one third-party set has its own command for this.
    regenerate = cells.config_section("ainc").get("regenerate")
    if regenerate:
        commands = [shlex.split(regenerate)]

    def run() -> bool:
        return all(subprocess.run(argv, cwd=root).returncode == 0 for argv in commands)

    if level >= Level.SAFE:
        return run()
    passed, changed = run_and_undo(root, run, GENERATED)
    if changed:
        tty.perror("These generated files are out of date (`bargo chores` regenerates them):")
        for path in changed:
            tty.perror(f"  {path}")
    return passed and not changed


def suggestions(_: Level) -> bool:
    return apply_suggestions([], clippy=True)


def fmt(level: Level) -> StepResult:
    argv = ["buck2", "run", "--console=none", "-v0", "oss//build/ainc/tools:fmt", "--"]
    if level == Level.CHECK:
        argv.append("--check")
    elif level >= Level.FIX:
        argv.append("--unsafe-fixes")
    output = []
    with subprocess.Popen(
        argv, cwd=cells.project_root(), stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True
    ) as process:
        assert process.stdout is not None
        for line in process.stdout:
            print(line, end="", file=sys.stderr, flush=True)
            output.append(line)
        passed = process.wait() == 0
    return StepResult(passed, "" if passed else "".join(output))


# Generators that read files the formatter writes.
AFTER_FORMATTING = {"golf_guidance"}


def generators(section: dict[str, str]) -> list[Chore]:
    """A chore for each generator in `[ainc_generators]`: `<name>_fix` is the command that writes
    its files, `<name>_check` the one that compares them and changes nothing."""
    unknown = [key for key in section if not key.endswith(("_fix", "_check"))]
    if unknown:
        raise ValueError(f"[ainc_generators] keys end in _fix or _check, not {unknown}")
    result = []
    for name in sorted({key.rpartition("_")[0] for key in section}):
        fix, check = section.get(f"{name}_fix"), section.get(f"{name}_check")
        if fix is None or check is None:
            raise ValueError(f"[ainc_generators] {name} needs both {name}_fix and {name}_check")
        result.append(Chore(name, check=command(*shlex.split(check)), fix=command(*shlex.split(fix))))
    return result


def chores() -> list[Chore]:
    """In the order they run. Fixes that change code come before formatting, and formatting comes
    before the compiler warnings, so the warnings are about the fixed code."""
    oss = cells.oss_root()
    result = []
    tool = header_tool()
    if tool:
        result.append(
            Chore(
                "copyright headers",
                check=command(sys.executable, str(tool), "--check"),
                fix=command(sys.executable, str(tool)),
            )
        )
    else:
        tty.pwarn("add_copyright_header.py not found; not checking copyright headers.")
    generator_chores = generators(cells.config_section("ainc_generators"))
    after_formatting = [chore for chore in generator_chores if chore.name in AFTER_FORMATTING]
    checks = lint.checks()
    if test_targets := checks.pop("test_targets", None):
        result.append(
            Chore(
                "test_targets",
                check=command(*test_targets),
                fix=command(*test_targets, "--", "--fix-unit-tests"),
            )
        )
    result += [
        Chore("generated files", check=sync, fix=sync),
        # Other generated files, from [ainc_generators] in .buckconfig, before formatting.
        *[chore for chore in generator_chores if chore.name not in AFTER_FORMATTING],
        Chore("compiler and clippy suggestions", check=None, fix=suggestions, fix_level=Level.FIX),
        Chore("formatting and ruff lints", check=fmt, fix=fmt),
        *after_formatting,
        *[Chore(name, check=command(*argv)) for name, argv in checks.items()],
        Chore(
            "compiler warnings, clippy, rustdoc and Python types",
            check=command("buck2", "run", "--console=none", "-v0", "oss//build/ainc/tools:check", "--", "--clippy"),
        ),
        Chore(
            "licences and advisories",
            check=command("cargo", "deny", "--manifest-path", str(oss / "Cargo.toml"), "check"),
        ),
    ]
    # More checks, from [ainc_chores] in .buckconfig: a name, and the command to run.
    result += [
        Chore(name, check=command(*shlex.split(argv))) for name, argv in cells.config_section("ainc_chores").items()
    ]
    return result


def run(level: Level) -> bool:
    root = cells.project_root()
    results: list[tuple[str, str, str]] = []
    pr_check = level == Level.CHECK and os.environ.get("GITHUB_EVENT_NAME") == "pull_request"
    for chore in chores():
        flag = PR_SKIP_FLAGS.get(chore.name)
        if pr_check and flag and os.environ.get(flag) == "1":
            results.append((chore.name, "skipped", ""))
            continue
        fixing = chore.fix is not None and level >= chore.fix_level
        step = chore.fix if fixing else chore.check
        if step is None:
            continue
        tty.perror(f"\n==> {chore.name}{' (fixing)' if fixing else ''}", color=tty.bcolors.BOLD)
        before = digests(root, dirty_files(root, []))
        result = step(level)
        passed = result.passed if isinstance(result, StepResult) else result
        output = result.output if isinstance(result, StepResult) and not passed else ""
        changed = changed_files(before, digests(root, dirty_files(root, []))) if fixing else []
        if changed:
            tty.perror(f"Changed {len(changed)} file{'s' if len(changed) != 1 else ''}:")
            for path in changed:
                tty.perror(f"  {path}")
        if not passed:
            results.append((chore.name, "FAILED", output))
        elif changed:
            results.append((chore.name, "fixed", ""))
        else:
            results.append((chore.name, "ok", ""))

    tty.perror("\n==> summary", color=tty.bcolors.BOLD)
    colors = {
        "ok": tty.bcolors.OKGREEN,
        "fixed": tty.bcolors.OKCYAN,
        "skipped": tty.bcolors.OKBLUE,
        "FAILED": tty.bcolors.FAIL,
    }
    for name, result, output in results:
        tty.perror(f"  {result:<7} {name}", color=colors[result])
        for line in output.splitlines():
            tty.perror(f"    {line}")
    return all(result != "FAILED" for _, result, _ in results)
