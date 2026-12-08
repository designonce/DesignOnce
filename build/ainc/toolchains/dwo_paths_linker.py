#!/usr/bin/env python3
# Copyright (C) 2026 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0

"""
Runs a GNU-style linker, then writes the real paths of split debug info into the linked file.

USAGE: `dwo_paths_linker.py LINKER [ARGS...]`

With content-based paths, an action writes each output to a path that has the placeholder
`output_artifacts` where the hash of the output's content goes. Buck2 moves the output to its real
path after the action. A compile with `-gsplit-dwarf` writes the path of its debug info file into
the object (`DW_AT_dwo_name`): the object itself with `-gsplit-dwarf=single`, the `.dwo` with
`-gsplit-dwarf=split`. The compile cannot know the hash, so that path has the placeholder, and a
linked file copies it. Debuggers and `dwp` would then look for the debug info at a path that does
not exist.

When split debug info and content-based paths are on, the prelude adds these arguments to each link
(cxx/link.bzl and rust/build.bzl):

    --rewrite-content-based-dwo-paths PATHS_FILE --content-based-dwo-suffix SUFFIX

PATHS_FILE lists the real paths of the link's split debug info files, one on each line. SUFFIX is
`.o` or `.dwo`. The arguments come before the other arguments for a C++ link, and in an `@` file
that rustc passes on to the linker for a Rust link.

This script removes those arguments, runs the linker, then looks in the output for each placeholder
path of a listed file that ends with SUFFIX. In each one it finds, it writes the file's hash in
place of `output_artifacts`. The hash has 16 characters, the same as the placeholder, so no offsets
in the file change.

The script does not know which part of the path is the hash, so it tries each part that has 16
hexadecimal digits. A placeholder path made from the wrong part does not occur in the output.

The linker runs unchanged when the arguments are not there. Debug sections that the linker
compresses are not rewritten.
"""

import mmap
import os
import re
import shlex
import subprocess
import sys
import tempfile

PATHS_FLAG = "--rewrite-content-based-dwo-paths"
SUFFIX_FLAG = "--content-based-dwo-suffix"
PLACEHOLDER = b"output_artifacts"
HASH = re.compile(r"[0-9a-f]{16}")


class Rewrite:
    def __init__(self):
        self.paths_files = []
        self.suffixes = []


def take_flags(args, rewrite, tmpdir):
    """Returns `args` without the rewrite flags, and `@` files that hold them replaced by copies
    without them. `args` are lines of an `@` file or arguments of the command line."""
    out = []
    i = 0
    while i < len(args):
        arg = args[i]
        if arg.strip() in (PATHS_FLAG, SUFFIX_FLAG) and i + 1 < len(args):
            target = rewrite.paths_files if arg.strip() == PATHS_FLAG else rewrite.suffixes
            target.append(unquote(args[i + 1].strip()))
            i += 2
            continue
        if arg.startswith("@") and os.path.isfile(arg[1:]):
            arg = filter_argfile(arg[1:], rewrite, tmpdir)
        out.append(arg)
        i += 1
    return out


def filter_argfile(path, rewrite, tmpdir):
    with open(path, encoding="utf-8", errors="surrogateescape") as f:
        text = f.read()
    if PATHS_FLAG not in text and "@" not in text:
        return "@" + path
    lines = text.splitlines()
    filtered = take_flags(lines, rewrite, tmpdir)
    if filtered == lines:
        return "@" + path
    fd, new_path = tempfile.mkstemp(suffix=".args", dir=tmpdir)
    with os.fdopen(fd, "w", encoding="utf-8", errors="surrogateescape") as f:
        f.write("".join(line + "\n" for line in filtered))
    return "@" + new_path


def unquote(arg):
    parts = shlex.split(arg)
    return parts[0] if len(parts) == 1 else arg


def expand(args, depth=0):
    """All arguments, with `@` files read as the GNU tools read them."""
    out = []
    for arg in args:
        if arg.startswith("@") and depth < 10 and os.path.isfile(arg[1:]):
            with open(arg[1:], encoding="utf-8", errors="surrogateescape") as f:
                out.extend(expand(shlex.split(f.read()), depth + 1))
        else:
            out.append(arg)
    return out


def output_path(args):
    output = None
    for i, arg in enumerate(args):
        if arg == "-o" and i + 1 < len(args):
            output = args[i + 1]
    return output


def placeholders(rewrite):
    """Maps the part of each placeholder path after `output_artifacts` to a list of
    (part before it, hash)."""
    found = {}
    for paths_file in rewrite.paths_files:
        with open(paths_file, encoding="utf-8", errors="surrogateescape") as f:
            paths = [unquote(line.strip()) for line in f if line.strip()]
        for path in paths:
            if not any(path.endswith(suffix) for suffix in rewrite.suffixes):
                continue
            parts = path.split("/")
            for i, part in enumerate(parts):
                if not HASH.fullmatch(part):
                    continue
                before = os.fsencode("/".join(parts[:i] + [""]))
                after = os.fsencode("/".join([""] + parts[i + 1 :]))
                entry = (before, part.encode())
                options = found.setdefault(after, [])
                if entry not in options:
                    options.append(entry)
    return found


def rewrite_output(output, found):
    if not found or os.path.getsize(output) == 0:
        return
    with open(output, "r+b") as f, mmap.mmap(f.fileno(), 0) as data:
        start = data.find(PLACEHOLDER)
        while start != -1:
            end = start + len(PLACEHOLDER)
            stop = data.find(b"\0", end)
            if stop == -1:
                break
            hashes = {
                digest
                for before, digest in found.get(data[end:stop], [])
                if start >= len(before) and data[start - len(before) : start] == before
            }
            # Two files with the same placeholder path but different content: there is no way to
            # tell which one this string means, so leave it.
            if len(hashes) == 1:
                data[start:end] = hashes.pop()
            start = data.find(PLACEHOLDER, end)
        data.flush()


def main():
    linker, args = sys.argv[1], sys.argv[2:]
    rewrite = Rewrite()
    with tempfile.TemporaryDirectory(prefix="dwo_paths_linker") as tmpdir:
        args = take_flags(args, rewrite, tmpdir)
        if not rewrite.paths_files:
            # Nothing was written to tmpdir.
            os.rmdir(tmpdir)
            os.execvp(linker, [linker] + args)
        result = subprocess.run([linker] + args)
        if result.returncode != 0:
            return result.returncode
        output = output_path(expand(args))
        if output is None:
            print("dwo_paths_linker.py: found no -o argument", file=sys.stderr)
            return 1
        rewrite_output(output, placeholders(rewrite))
    return 0


if __name__ == "__main__":
    sys.exit(main())
