# Copyright (C) 2023 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0

import sys
import argparse
from typing import NamedTuple, Optional
from pathlib import Path

from buck2.ainc.bargo.cells import local_label, project_root


def _to_target(dep: str) -> str:
    # root//x is written //x, or oss//x in the public repo
    dep = local_label(dep)

    if "//" in dep and ":" in dep:
        return dep
    elif "//" in dep:
        name = dep.split("/")[-1]
        return f"{dep}:{name}"
    elif ":" in dep:
        raise Exception("requires a full target path like //path/to/target:target")
    return f"third_party//rust:{dep}"


class Args(NamedTuple):
    cmd: str
    dev: bool
    package: Path
    output: Optional[Path]
    deps: list[str]
    recursive: bool
    interactive: bool
    query: Optional[str]
    all: bool
    third_party: bool
    local: bool
    target: Optional[str]
    cell_root: Path
    no_fetch: bool

    # gen
    gen: bool
    gen_packages: list[Path]
    gen_stdout: bool

    # fix
    fix_clippy: bool

    # chores
    chores_check: bool
    chores_fix: bool

    # new
    name: Optional[str]
    bin: bool

    # fixdeps
    fix_targets: list[str]

    # "$@"
    rest: list[str]

    @staticmethod
    def parse() -> "Args":
        parser = argparse.ArgumentParser(description="Add dependencies to BUCK files")
        parser.set_defaults(
            cmd=None,
            gen_packages=[],
            output=None,
            interactive=False,
            third_party=False,
            local=False,
            cell_root=None,
            target=None,
            recursive=False,
            query=None,
            deps=[],
            dev=False,
            name=None,
            bin=False,
            all=False,
            no_fetch=False,
            gen_stdout=False,
            fix_targets=[],
            fix_clippy=False,
            chores_check=False,
            chores_fix=False,
            rest=[],
        )
        parser.add_argument("--cell-root", type=Path)

        sp = parser.add_subparsers(help="Subcommands")

        package_arg = lambda sp: sp.add_argument(
            "--package", "-p", type=Path, default=Path("."), help="a directory with a BUCK file to modify"
        )

        def deptype_args(sp: argparse.ArgumentParser, verb: str):
            sp.add_argument("--dev", default=False, action="store_true", help=f"{verb} test_deps instead of deps list")
            sp.add_argument("--bin", default=False, action="store_true", help=f"{verb} bin_deps instead of deps list")
            sp.add_argument("--target", type=str, help=f"{verb} specific target")

        def interactive_arg(sp):
            sp.add_argument(
                "--interactive", "-i", action="store_true", help="Opens a filter panel to choose dependencies"
            )
            sp.add_argument("--query", "-q", type=str, help="Pre-filter the interactive target query popup")
            sp.add_argument("--all", action="store_true", help="Remove all deps matching the query")

        deps_positional = lambda sp, help: sp.add_argument(
            "deps", type=str, nargs="*", default=[], action="store", metavar="TARGET", help=help
        )
        output_arg = lambda sp: sp.add_argument(
            "--output", "-o", type=Path, help="Write the modified BUCK file to another path"
        )
        no_fetch_arg = lambda sp: sp.add_argument(
            "--no-fetch", action="store_true", help="Don't run cargo fetch. Useful in scripting."
        )
        fix_targets_arg = lambda sp: sp.add_argument(
            "fix_targets",
            metavar="TARGET_EXPR",
            nargs="+",
            type=str,
            help="A target expression, like oss//golf/...",
        )

        help = sp.add_parser("help", help="Show extra help / examples")
        help.set_defaults(cmd="help", gen=False, package=Path("."))

        fix_deps = sp.add_parser("fix-deps", help="Fix missing or unused dependencies")
        fix_deps.set_defaults(cmd="fixdeps", gen=False, package=Path("."))
        fix_targets_arg(fix_deps)
        no_fetch_arg(fix_deps)

        fix = sp.add_parser("fix", help="Applies rustfix suggestions")
        fix.set_defaults(cmd="fix", gen=False, package=Path("."))
        fix.add_argument("--clippy", action="store_true", dest="fix_clippy", help="Use clippy to generate suggestions")
        fix_targets_arg(fix)

        lint = sp.add_parser("lint", help="Check API documentation, binding declarations and repository architecture")
        lint.set_defaults(cmd="lint", gen=False, package=Path("."))
        lint.add_argument("rest", metavar="CHECK", nargs="*", help="Named checks; defaults to every repository lint")

        chores = sp.add_parser(
            "chores",
            help="Run what CI checks, apart from builds and tests, and fix what has only one fix",
        )
        chores.set_defaults(cmd="chores", gen=False, package=Path("."))
        chores_level = chores.add_mutually_exclusive_group()
        chores_level.add_argument(
            "--check", dest="chores_check", action="store_true", help="Only report problems, change nothing"
        )
        chores_level.add_argument(
            "--fix",
            dest="chores_fix",
            action="store_true",
            help="Also apply every compiler, clippy and ruff suggestion, including ones that can change behaviour",
        )

        test = sp.add_parser("test", help="Run buck2 tests with more cargo-like command line syntax")
        test.set_defaults(cmd="test", gen=False, package=Path("."))
        test.add_argument("rest", nargs=argparse.REMAINDER)

        new = sp.add_parser("new", help="Create a new rust library")
        new.set_defaults(cmd="new", gen=True)
        new.add_argument("--name", type=str, help="Override the name (default = last component of package path)")
        new.add_argument("--bin", action="store_true", help="Make a rust_binary() instead, write a main.rs")
        new.add_argument(
            "package", metavar="PATH", type=Path, help="The path to the package to create (should not already exist)"
        )
        no_fetch_arg(new)

        fetch = sp.add_parser("fetch", help="Alias for `cargo fetch`")
        fetch.set_defaults(cmd="fetch", gen=False, package=Path("."))
        fetch.add_argument("rest", nargs=argparse.REMAINDER)

        check = sp.add_parser("check", help="Alias for `buck2 run check`")
        check.set_defaults(cmd="check", gen=False, package=Path("."))
        check.add_argument("rest", nargs=argparse.REMAINDER)

        add = sp.add_parser("add", help="Add dependencies to BUCK files, and regenerate Cargo.toml")
        add.set_defaults(cmd="add", gen=True)
        package_arg(add)
        deptype_args(add, "Add to")
        interactive_arg(add)
        output_arg(add)
        add.add_argument("--third-party", "-t", action="store_true", help="Only search third_party// targets")
        add.add_argument("--local", "-l", action="store_true", help="Only search targets in the current cell")
        deps_positional(add, "The dependencies to add")
        no_fetch_arg(add)

        remove = sp.add_parser(
            "remove", aliases=["rm"], help="Add dependencies to BUCK files, and regenerate Cargo.toml"
        )
        remove.set_defaults(cmd="remove", gen=True)
        package_arg(remove)
        deptype_args(remove, "Remove from")
        interactive_arg(remove)
        output_arg(remove)
        deps_positional(remove, "The dependencies to add")
        no_fetch_arg(remove)

        ensure = sp.add_parser("ensure", help="Just adds # keep sorted to a dependency list")
        ensure.set_defaults(cmd="ensure", gen=False)
        package_arg(ensure)
        output_arg(ensure)
        deptype_args(ensure, "Ensure")
        no_fetch_arg(ensure)

        gen = sp.add_parser("gen", help="Regenerate Cargo.toml")
        gen.set_defaults(cmd="gen", gen=True, package=None)
        gen.add_argument(
            "gen_packages",
            type=Path,
            nargs="*",
            default=[],
            metavar="PACKAGES",
            help="List of package directories or BUCK file paths",
        )
        gen.add_argument("--recursive", "-r", action="store_true", help="Search PACKAGES recursively for BUCK files")
        gen.add_argument(
            "--stdout",
            dest="gen_stdout",
            action="store_true",
            help="Write output to stdout instead of overwriting files on disk",
        )
        no_fetch_arg(gen)

        p = parser.parse_args()
        if not p.cmd:
            parser.print_help(file=sys.stderr)
            sys.exit(1)

        p.deps = [_to_target(dep) for dep in p.deps]
        if p.cmd != "gen":
            p.gen_packages = p.gen_packages + [Path(p.package)]
        if p.cmd == "gen" and not p.recursive and not p.gen_packages:
            p.gen_packages = [Path(".")]

        # the project root: package paths are made into labels with cells.package_label
        p.cell_root = p.cell_root or project_root()

        if p.gen_stdout:
            p.no_fetch = True

        args = Args(**vars(p))

        return args


EXAMPLES = """Examples

# full syntax
bargo add -p oss/golf oss//golf/crates/golf_internal:golf_internal

# -p defaults to .
cd oss/golf
bargo add oss//golf/crates/golf_internal:golf_internal

# without a full target path, assumes you mean third_party//rust:XXX
bargo add serde
bargo rm serde

# these will use gum to query for a target to add or remove
# for removal, it lists the current dependencies for you.
bargo add
bargo add -q serde # pre-filter the list
bargo add --help # for more options, like "-l | --local" to narrow the search

# regenerate Cargo.toml files
bargo gen oss/golf     # single package
bargo gen              # defaults to .
bargo gen -r           # recursive
bargo gen -r oss       # recursive in oss/

# what CI checks, apart from builds and tests
bargo chores --check   # report problems, change nothing
bargo lint             # repository checks, independent of the crates selected for bargo check
bargo chores           # also fix headers, formatting and generated files
bargo chores --fix     # also apply every compiler, clippy and ruff suggestion

# add missing deps, remove unused ones.
#
# note:
# - you will generally have to run this a few times
# - this will build all the targets in the TARGET_EXPR,
#   so you should generally narrow it down
#
bargo fix-deps oss//golf:

# although you can run on the whole repo.
bargo fix-deps

"""
