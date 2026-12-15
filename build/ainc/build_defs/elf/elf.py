# Copyright (C) 2026 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0

"""Copies and patches ELF files for elf_patch and elf_bundle (defs.bzl).

`patch` copies one file and patches the copy. `bundle` copies shared libraries and every library
they need, resolved through each file's RUNPATH or RPATH, into one flat directory, and patches each
copy the same way.
"""

import argparse
import fnmatch
import os
import re
import shutil
import subprocess
import sys

_NEEDED = re.compile(r"\(NEEDED\)\s+Shared library: \[(.+)\]")
_RUNPATH = re.compile(r"\((RUNPATH|RPATH)\)\s+Library (?:runpath|rpath): \[(.*)\]")
_NEED_NAME = re.compile(r"\bName: (\S+)")
_GLIBC = re.compile(r"GLIBC_(\d+(?:\.\d+)+)")
_LIBGCC = re.compile(r"GCC_(\d+(?:\.\d+)+)")


def _run(*cmd):
    return subprocess.run(cmd, check=True, capture_output=True, text=True).stdout


def _dynamic(args, path):
    """(NEEDED names, search directories) from the dynamic section."""
    text = _run(args.readelf, "-d", "-W", path)
    needed = _NEEDED.findall(text)
    paths = {kind: value for kind, value in _RUNPATH.findall(text)}
    # The loader ignores RPATH when RUNPATH is present.
    search = paths.get("RUNPATH", paths.get("RPATH", ""))
    origin = os.path.dirname(os.path.abspath(path))
    dirs = [d.replace("$ORIGIN", origin).replace("${ORIGIN}", origin) for d in search.split(":") if d]
    return needed, dirs


def _version(text):
    return tuple(int(part) for part in text.split("."))


def _version_needs(args, path):
    """Symbol version names the file needs, from its version needs section only.

    A bundled library's own version definitions, such as libgcc_s's, are not needs.
    """
    text = _run(args.readelf, "-V", "-W", path)
    start = text.find("Version needs section")
    if start < 0:
        return []
    # readelf separates its sections with a blank line.
    section = text[start:].split("\n\n", 1)[0]
    return _NEED_NAME.findall(section)


def _copy_and_patch(args, src, dst):
    shutil.copyfile(src, dst)
    os.chmod(dst, 0o755)
    if args.strip:
        _run(args.strip_tool, "--strip-unneeded", dst)
    if args.interpreter:
        _run(args.patchelf, "--set-interpreter", args.interpreter, dst)
    if args.rpath is not None:
        if args.rpath:
            _run(args.patchelf, "--set-rpath", args.rpath, dst)
        else:
            _run(args.patchelf, "--remove-rpath", dst)


def _check_versions(args, paths):
    """Fail if a file needs a GLIBC_ or GCC_ (libgcc_s) version above the ceiling."""
    ceilings = [
        (prefix, pattern, maximum)
        for prefix, pattern, maximum in [("GLIBC", _GLIBC, args.max_glibc), ("GCC", _LIBGCC, args.max_libgcc)]
        if maximum
    ]
    if not ceilings:
        return
    for path in paths:
        names = _version_needs(args, path)
        for prefix, pattern, maximum in ceilings:
            versions = [m.group(1) for name in names if (m := pattern.fullmatch(name))]
            required = max(versions, key=_version, default=None)
            if required and _version(required) > _version(maximum):
                sys.exit(
                    "{} needs {}_{}, above the ceiling {}_{}".format(
                        os.path.basename(path), prefix, required, prefix, maximum
                    )
                )


def _patch(args):
    _copy_and_patch(args, args.src, args.out)
    _check_versions(args, [args.out])
    if args.allow_needed:
        needed, _ = _dynamic(args, args.out)
        for name in needed:
            if not any(fnmatch.fnmatchcase(name, pattern) for pattern in args.allow_needed):
                sys.exit(f"{args.out} needs unexpected shared library {name}")


def _bundle(args):
    def excluded(name):
        return any(fnmatch.fnmatchcase(name, pattern) for pattern in args.exclude)

    os.makedirs(args.out)
    # Bundled file name -> the file it was copied from.
    found = {}
    unresolved = {}
    queue = [(os.path.basename(lib), lib) for lib in args.lib]
    while queue:
        name, path = queue.pop()
        if name in found:
            continue
        found[name] = path
        needed, dirs = _dynamic(args, path)
        for dep in needed:
            if dep in found or excluded(dep):
                continue
            candidates = [os.path.join(d, dep) for d in dirs if os.path.exists(os.path.join(d, dep))]
            if candidates:
                queue.append((dep, os.path.realpath(candidates[0])))
            else:
                unresolved.setdefault(dep, name)

    # The loader satisfies a NEEDED entry with any object of that soname already loaded, so a
    # name another bundled library brought in is resolved too.
    missing = {dep: by for dep, by in unresolved.items() if dep not in found}
    if missing:
        sys.exit(
            "not found on any RUNPATH or RPATH: "
            + ", ".join(f"{dep} (needed by {by})" for dep, by in sorted(missing.items()))
        )

    outs = []
    for name, path in sorted(found.items()):
        dst = os.path.join(args.out, name)
        _copy_and_patch(args, path, dst)
        outs.append(dst)
    _check_versions(args, outs)


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--patchelf", required=True)
    parser.add_argument("--readelf", required=True)
    parser.add_argument("--strip-tool", required=True)
    parser.add_argument("--interpreter")
    parser.add_argument("--rpath", help="New RUNPATH. Empty removes RUNPATH and RPATH.")
    parser.add_argument("--strip", action="store_true")
    parser.add_argument("--max-glibc", help="Fail if any output needs a newer GLIBC_ symbol version.")
    parser.add_argument("--max-libgcc", help="Fail if any output needs a newer GCC_ (libgcc_s) symbol version.")
    sub = parser.add_subparsers(required=True)

    p = sub.add_parser("patch")
    p.add_argument("--src", required=True)
    p.add_argument("--out", required=True)
    p.add_argument("--allow-needed", action="append", default=[])
    p.set_defaults(func=_patch)

    p = sub.add_parser("bundle")
    p.add_argument("--lib", action="append", required=True)
    p.add_argument("--exclude", action="append", default=[])
    p.add_argument("--out", required=True)
    p.set_defaults(func=_bundle)

    args = parser.parse_args()
    args.func(args)


if __name__ == "__main__":
    main()
