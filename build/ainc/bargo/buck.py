# Copyright (C) 2023 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0

import io
import sys
import json
from subprocess import PIPE, Popen, run
from pathlib import Path
from typing import IO, NamedTuple, Optional

from buck2.ainc.bargo import gum
from buck2.ainc.bargo.cells import config_section, local_label, package_label
from buck2.ainc.bargo.args import Args


def find_main_targets(args: Args, package: Path) -> list[str]:
    expr = f'kind("^rust_library|rust_binary$", {package_label(package)}:)'
    targets = run(["buck2", "uquery", expr, "--console=super"], stdout=PIPE, stderr=PIPE)
    if targets.returncode != 0:
        print(targets.stderr.decode("utf-8"), file=sys.stderr)
        return []
    return [target.strip() for target in (targets.stdout.decode("utf-8").splitlines()) if not target.startswith("bin-")]


class BuckTarget(NamedTuple):
    cell: str
    package: Path
    target_name: str

    def __str__(self) -> str:
        return f"{self.cell}//{self.package}:{self.target_name}"

    def map_name(self, func) -> "BuckTarget":
        return BuckTarget(cell=self.cell, package=self.package, target_name=func(self.target_name))

    @staticmethod
    def parse(target: str) -> "BuckTarget":
        cell, x, rest = target.partition("//")
        if not x:
            raise Exception(f"Invalid target format, expected //: {target}")
        package, x, target_name = rest.partition(":")
        if not x:
            raise Exception(f"Invalid target format, expected : {target}")
        return BuckTarget(cell=cell, package=Path(package), target_name=target_name)


class GenTargetAttrs(NamedTuple):
    manifest_path: Optional[str]


def find_cargo_targets_multi(args: Args, packages: list[Path]) -> dict[BuckTarget, GenTargetAttrs]:
    expr = " + ".join([f"{package_label(package)}:" for package in packages])
    expr = f'kind("^(gen_cargo|umbrella_crate_file)$", {expr})'
    cmd = ["buck2", "uquery", "--json", "--console=super", "-a^(manifest_path)$", expr]
    uquery = Popen(cmd, stdout=PIPE, stderr=PIPE)
    assert uquery.stdout
    assert uquery.stderr
    stderr = None
    decoded = None
    try:
        stdout, stderr = uquery.communicate()
        decoded = json.load(io.BytesIO(stdout))
        stderr = stderr.decode("utf-8")
    except (ValueError, UnicodeDecodeError):
        # not JSON: the error output is printed below
        pass
    uquery.wait()
    if uquery.returncode != 0 or not decoded:
        print(stderr, file=sys.stderr)
        return {}

    return {BuckTarget.parse(k): GenTargetAttrs(**v) for k, v in decoded.items()}


def find_cargo_targets(args: Args, package: Path) -> list[str]:
    expr = f"{package_label(package)}:"
    targets = run(["buck2", "targets", expr, "--console=super"], stdout=PIPE, stderr=PIPE)
    if targets.returncode != 0:
        print(targets.stderr.decode("utf-8"), file=sys.stderr)
        return []
    return [target.strip() for target in (targets.stdout.decode("utf-8").splitlines()) if target.endswith("-cargo")]


def uquery_targets_add(args: Args) -> tuple[list[str], bool]:
    # in the public repo oss// is the root cell, so this can list it twice, which uquery merges
    ci_targets = " + ".join(f"{cell}//..." for cell in config_section("ainc")["ci_cells"].split())
    local = f'kind("rust_library", {ci_targets})'
    third_party = 'attrfilter(visibility, "PUBLIC", kind("alias", third_party//...))'
    if args.local:
        query = local
        modestr = " [from //]"
    elif args.third_party:
        query = third_party
        modestr = " [from third_party//]"
    else:
        query = " + ".join([local, third_party])
        modestr = ""

    if args.query:
        query = f'filter("{args.query}", {query})'
    # don't filter out
    target_itself = "^$"
    return uquery_select(args, target_itself, query, placeholder=f"Query dependencies to add{modestr}")


def uquery_select(
    args: Args, target_itself: str, query: str, placeholder: str = "Filter targets"
) -> tuple[list[str], bool]:
    uquery = Popen(["buck2", "uquery", query], stdout=PIPE, stderr=PIPE)
    filter1 = Popen(["rg", "^(root|oss|ainc|third_party)//"], stdin=uquery.stdout, stdout=PIPE)
    filter2 = Popen(["rg", "-v", f"^{target_itself}$"], stdin=filter1.stdout, stdout=PIPE)
    to_close: list[IO[bytes]] = []
    to_wait: list[Popen[bytes]] = []

    try:
        if args.query:
            filter3 = Popen(["rg", args.query], stdin=filter2.stdout, stdout=PIPE)
            if filter2.stdout is not None:
                to_close.append(filter2.stdout)
            to_wait.append(filter2)
            filter2 = filter3

        with uquery, filter1, filter2:
            buffered = b"\n".join(
                local_label(line.decode("utf-8").strip()).encode("utf-8")
                for line in filter2.communicate()[0].strip().splitlines()
            )
            uquery.wait()
            if uquery.returncode != 0:
                if uquery.stderr:
                    print(uquery.stderr.read().decode("utf-8"), file=sys.stderr)
                return [], False
            if not buffered:
                return [], False
            if args.all:
                return [line.decode("utf-8").strip() for line in buffered.splitlines()], True
            else:
                return gum.filter(buffered, placeholder=placeholder)
    finally:
        for x in to_close:
            x.close()
        for x in to_wait:
            x.wait()


def uquery_targets_remove(args: Args) -> tuple[list[str], bool]:
    if args.target:
        target = args.target
    else:
        mains = find_main_targets(args, args.package)
        target = " + ".join(mains)
    if target:
        query = f"deps({target}, 1)"
        return uquery_select(args, target, query, placeholder=f"Query dependencies to remove from {target}")
    else:
        return [], False
