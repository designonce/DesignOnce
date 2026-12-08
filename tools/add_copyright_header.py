#!/usr/bin/env python3

# Copyright (C) 2023 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0

"""
USAGE:
`oss/tools/add_copyright_header.py [--check] [--verbose] [--git-staged] [paths...]`

Adds the right copyright header to the start of each source file that git knows about (tracked, or
untracked and not ignored).

Files in the open-source part of the code get the open-source header (MIT OR Apache-2.0). In the private repo that is
everything under `oss/`, and everything else gets the private header. In the public repo (where
this folder is `tools/` at the root) every file gets the open-source header. The public repo is the
one whose .buckconfig sets `[ainc] oss_repo = true`.

A file that has the other kind of header gets it replaced, keeping its year. This is how a file
copied into `oss/` from private code gets its new header.

Vendored, copied or generated files are skipped in either of two ways:

- A `.vendored` file skips files in its folder and below: each line is a pattern for paths relative
  to that folder (`*` also matches `/`, `#` starts a comment), and an empty file skips the whole
  folder. The `.vendored` at the root lists files skipped anywhere, such as `*pnpm-lock.yaml`.
- A file with `@vendored` or `@generated` in its first 20 lines is skipped.

With `--check`, nothing is changed: the script prints each file with a missing or wrong header and
exits 1 if there are any.
"""

import argparse
import datetime
import fnmatch
import json
import os
import re
import subprocess
import sys
from functools import cache, partial
from pathlib import Path
from typing import NamedTuple, Optional

eprint = partial(print, file=sys.stderr)

PRIVATE_TEXT = """Copyright (C) {year} Admix Pty. Ltd. - All Rights Reserved.
Unauthorized copying of this file, via any medium is strictly prohibited.
Proprietary and confidential."""

OSS_TEXT = """Copyright (C) {year} Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0"""

# The last line of each header, used to find where a header ends.
PRIVATE_END = "Proprietary and confidential."
# Any SPDX line, so a header with another licence is found and replaced.
OSS_END = "SPDX-License-Identifier:"

COPYRIGHT_LINE = re.compile(r"Copyright \(C\) (\d{4}) Admix Pty\. Ltd\.")

VENDORED_FILE = ".vendored"
SKIP_TAGS = ("@vendored", "@generated")


class Style(NamedTuple):
    """How to write a header as a comment."""

    # Prefix for each line; or, when `block_end` is set, the text before the first line.
    start: str
    block_end: Optional[str] = None

    def render(self, text: str) -> str:
        if self.block_end is not None:
            return f"{self.start}{text}{self.block_end}\n"
        return "".join(f"{self.start}{line}\n" for line in text.splitlines())


BLOCK = Style("/* ", " */")
HASH = Style("# ")
SLASH = Style("// ")
DASH = Style("-- ")
COLON = Style(":: ")

# Keyed by file suffix, or by file name for files without one.
STYLES = {
    ".rs": BLOCK,
    ".css": BLOCK,
    # Hash comments rather than a docstring, so the module documentation stays the docstring.
    ".py": HASH,
    # The buck2 prelude uses # comments, and its documentation generator looks for them.
    ".bzl": HASH,
    ".bxl": HASH,
    # Copybara config
    ".sky": HASH,
    "BUCK": HASH,
    "PACKAGE": HASH,
    ".sh": HASH,
    ".nix": HASH,
    ".toml": HASH,
    ".yaml": HASH,
    ".yml": HASH,
    ".ps1": HASH,
    ".envrc": HASH,
    ".wgsl": SLASH,
    ".lua": DASH,
    ".bat": COLON,
}


def style_for(path: Path) -> Optional[Style]:
    # Files that Copybara renames on export, such as `.envrc.oss` to `.envrc`, use the style of
    # their exported name.
    if path.suffix == ".oss":
        path = path.with_suffix("")
    return STYLES.get(path.suffix or path.name)


class Repo(NamedTuple):
    root: Path
    # Path prefix of the open-source code: "oss/" in the private repo, "" in the public repo.
    oss_prefix: str

    @staticmethod
    def find() -> "Repo":
        out = subprocess.run(["git", "rev-parse", "--show-toplevel"], check=True, capture_output=True, text=True)
        root = Path(out.stdout.strip())
        key = "ainc.oss_repo"
        out = subprocess.run(["buck2", "audit", "config", "--json", key], cwd=root, check=True, capture_output=True)
        oss_prefix = "" if json.loads(out.stdout).get(key) == "true" else "oss/"
        return Repo(root, oss_prefix)

    def is_oss(self, path: Path) -> bool:
        return path.as_posix().startswith(self.oss_prefix)

    def is_foreign(self, path: Path) -> bool:
        """Whether a `.vendored` file in one of `path`'s folders lists it."""
        return any(
            fnmatch.fnmatchcase(path.relative_to(folder).as_posix(), p)
            for folder in path.parents
            for p in vendored_patterns(self.root / folder)
        )


@cache
def vendored_patterns(folder: Path) -> list[str]:
    """The patterns in `folder`'s `.vendored`, relative to `folder`."""
    try:
        text = (folder / VENDORED_FILE).read_text()
    except FileNotFoundError:
        return []
    patterns = [line.strip() for line in text.splitlines()]
    return [p for p in patterns if p and not p.startswith("#")] or ["*"]


def expected_text(repo: Repo, path: Path, year: str) -> str:
    template = OSS_TEXT if repo.is_oss(path) else PRIVATE_TEXT
    return template.format(year=year)


class Header(NamedTuple):
    """An existing header: the lines it covers and what it says."""

    first: int
    last: int
    year: str
    text: str


def find_header(lines: list[str]) -> Optional[Header]:
    """Finds a header in the first 20 lines, ignoring comment markers."""
    for first in range(min(20, len(lines))):
        m = COPYRIGHT_LINE.search(lines[first])
        if not m:
            continue
        for last in range(first, min(first + 5, len(lines))):
            if PRIVATE_END in lines[last] or OSS_END in lines[last]:
                text = "\n".join(strip_comment(line) for line in lines[first : last + 1])
                # A block comment can have `/*` and `*/` on lines of their own around the text.
                if 0 < first and last + 1 < len(lines):
                    if lines[first - 1].strip() == "/*" and lines[last + 1].strip() == "*/":
                        first, last = first - 1, last + 1
                return Header(first, last, m.group(1), text)
        return None
    return None


def strip_comment(line: str) -> str:
    line = line.strip()
    for marker in ("/*", "#", "//", "--", "::", '"""'):
        if line.startswith(marker):
            line = line[len(marker) :]
            break
    for marker in ("*/", '"""'):
        if line.endswith(marker):
            line = line[: -len(marker)]
            break
    return line.strip()


def is_tagged(lines: list[str]) -> bool:
    """Whether the file says it is vendored or generated in its first 20 lines."""
    return any(tag in line for line in lines[:20] for tag in SKIP_TAGS)


def fix_lines(repo: Repo, path: Path, lines: list[str]) -> Optional[list[str]]:
    """Returns the file's lines with the right header, or None if they are already right or the
    file is tagged `@vendored` or `@generated`."""
    if is_tagged(lines):
        return None
    style = style_for(path)
    assert style is not None
    # write the header with the file's own line endings
    newline = "\r\n" if lines and lines[0].endswith("\r\n") else "\n"
    header = find_header(lines)
    if header is not None:
        want = expected_text(repo, path, header.year)
        if header.text == want:
            return None
        rendered = style.render(want).replace("\n", newline)
        return lines[: header.first] + rendered.splitlines(keepends=True) + lines[header.last + 1 :]

    rendered = style.render(expected_text(repo, path, str(datetime.date.today().year))).replace("\n", newline)
    # `#![` starts a Rust inner attribute, not a shebang
    if lines and lines[0].startswith("#!") and not lines[0].startswith("#!["):
        # keep the shebang first, with a blank line before the header
        rest = lines[1:]
        out = [lines[0], newline, rendered]
    else:
        rest = lines
        out = [rendered]
    if rest and rest[0].strip():
        out.append(newline)
    return out + rest


def read_lines(path: Path, git_staged: bool) -> list[str]:
    if git_staged:
        # the colon reads the staged content: https://git-scm.com/docs/gitrevisions
        out = subprocess.run(["git", "show", f":{path}"], check=True, capture_output=True)
        return out.stdout.decode().splitlines(keepends=True)
    # newline="" keeps CRLF line endings as they are
    with open(path, newline="") as f:
        return f.read().splitlines(keepends=True)


def list_files(repo: Repo, paths: list[Path], git_staged: bool) -> list[Path]:
    """Files that should have a header.

    These are the files git knows about (tracked, or untracked and not ignored), or with
    `git_staged`, the files added or changed in the index.
    """
    if git_staged:
        command = ["git", "diff", "--cached", "--name-only", "--diff-filter=ACMR", "-z"]
    else:
        command = ["git", "ls-files", "--cached", "--others", "--exclude-standard", "--deduplicate", "-z"]
    out = subprocess.run([*command, "--", *map(str, paths)], check=True, capture_output=True)
    files = []
    for name in out.stdout.decode().split("\0"):
        if not name:
            continue
        path = Path(name)
        # Symlinks point at a file that is checked under its own path.
        if style_for(path) is None or path.is_symlink() or not path.is_file() or repo.is_foreign(path):
            continue
        files.append(path)
    return files


class Args(NamedTuple):
    verbose: bool
    check: bool
    git_staged: bool
    stdin_filename: Optional[Path]
    paths: list[Path]


def run_stdin(repo: Repo, args: Args) -> int:
    """Reads a file from stdin and writes it with the right header to stdout, for editors."""
    assert args.stdin_filename is not None
    content = sys.stdin.read()
    path = Path(os.path.relpath(args.stdin_filename.resolve(), repo.root))
    ignored = subprocess.run(["git", "check-ignore", "-q", str(path)], cwd=repo.root).returncode == 0
    if style_for(path) is None or repo.is_foreign(path) or ignored:
        sys.stdout.write(content)
        return 0
    lines = content.splitlines(keepends=True)
    fixed = fix_lines(repo, path, lines)
    if args.check:
        sys.stdout.write(content)
        if fixed is not None:
            eprint(f"Check failed: {args.stdin_filename}")
            return 1
        return 0
    sys.stdout.write("".join(fixed if fixed is not None else lines))
    return 0


def run() -> int:
    parser = argparse.ArgumentParser(description="Add or fix copyright headers")
    parser.add_argument("--verbose", action="store_true", help="Print each file that is changed")
    parser.add_argument(
        "--check", action="store_true", help="Change nothing; list files with a missing or wrong header"
    )
    parser.add_argument("--git-staged", action="store_true", help="With --check, check the staged content")
    parser.add_argument("--stdin-filename", type=Path, help="Read stdin as this file, write the result to stdout")
    parser.add_argument("paths", type=Path, nargs="*", help="Limit to these files or folders")
    args = Args(**vars(parser.parse_args()))

    repo = Repo.find()
    if args.paths == [Path("-")]:
        if args.stdin_filename is None:
            eprint("Please provide a filename for stdin using --stdin-filename FILENAME")
            return 1
        return run_stdin(repo, args)

    # Work from the repo root, so git paths and file paths are the same.
    paths = [Path(os.path.relpath(p.resolve(), repo.root)) for p in args.paths]
    os.chdir(repo.root)

    failed = []
    git_staged = args.git_staged and args.check
    for path in list_files(repo, paths, git_staged):
        lines = read_lines(path, git_staged)
        fixed = fix_lines(repo, path, lines)
        if fixed is None:
            continue
        if args.check:
            failed.append(path)
            print(path)
            continue
        with open(path, "w", newline="") as f:
            f.write("".join(fixed))
        if args.verbose:
            eprint(f"{path}: fixed header")

    if failed:
        eprint(f"{len(failed)} files have a missing or wrong copyright header.")
        eprint("Run `oss/tools/add_copyright_header.py` (in the public repo: `tools/add_copyright_header.py`).")
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(run())
