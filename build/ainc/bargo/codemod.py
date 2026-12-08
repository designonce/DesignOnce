# Copyright (C) 2023 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0

import sys
from subprocess import PIPE, Popen
from pathlib import Path
from typing import Optional

from buck2.ainc.bargo.args import Args

# FIXME: apparently ast-grep does not care that we require rust_library($$$) context.
# it seems to work with `rust_binary`. And also `go_library`...?
# This is fine for now. We do want it to work with rust_binary anyway.


def execute(rules: list[str], package: Path, out: Optional[Path] = None) -> bool:
    buckfile = package / "BUCK"
    with open(buckfile, "r") as input:
        # HACK: would be nice to just pipe it all together, very simple, but ast-grep
        # does not emit any output if it doesn't match anything. This is pretty stupid
        # if you ask me. So instead we will buffer every step and check if it's empty.
        original = input.read().encode("utf-8")
        prev = original
        for rule in rules:
            proc = Popen(
                ["ast-grep", "scan", "--stdin", "--inline-rules", rule, "--update-all"],
                stdin=PIPE,
                stdout=PIPE,
                stderr=PIPE,
            )
            assert proc.stdin
            assert proc.stdout
            assert proc.stderr
            with proc.stdin:
                proc.stdin.write(prev)
            with proc.stdout:
                next_stdout = proc.stdout.read()
            with proc.stderr:
                next_stderr = proc.stderr.read()
            proc.wait()
            assert proc.returncode == 0, next_stderr.decode("utf-8")
            if not next_stdout.strip():
                print(next_stderr.decode("utf-8"), end="", file=sys.stderr)
                pass
            else:
                prev = next_stdout
        buildifier = Popen(["buildifier", f"-path={buckfile}", "-"], stdin=PIPE, stdout=PIPE)
        stdout, _ = buildifier.communicate(prev)

    if out == Path("-"):
        sys.stdout.write(stdout.decode("utf-8"))
        return False
    else:
        if stdout == original:
            return False
        with open(out or buckfile, "wb") as output:
            output.write(stdout)
        return True


COMMA = ",\n      "


def _ensure_attr_rules(args: Args) -> list[str]:
    if args.dev:
        deps_attribute = "test_deps"
    elif args.bin:
        deps_attribute = "bin_deps"
    else:
        deps_attribute = "deps"
    return [
        f"""
id: ensure-attr-exists
language: python
rule:
  all:
  - pattern: 'rust_library($$$ARGS,)'
  - not:
      has:
        pattern: '{deps_attribute}'
        stopBy: end
fix: |
    rust_library(
        $$$ARGS,
        {deps_attribute} = [
            # keep sorted
        ],
    )
""",
        f"""
id: ensure-attr
language: python
rule:
  pattern: '[]'

    # the Nix version of ast-grep does not support nthChild, so we
    # can't yet catch non-empty deps lists without '# keep sorted'
    #
    # any:
    #   - pattern: '[]'
    #   - pattern: >
    #       [ $$$DEPS ]
    #     has:
    #       all:
    #         - kind: string
    #         - nthChild: 1

  inside:
    kind: keyword_argument
    has:
      field: name
      regex: "^{deps_attribute}$"
    inside:
      pattern:
        context: rust_library($$$)
        selector: argument_list
fix: |
  [
      # keep sorted
  ]
  """,
        f"""
id: ensure-attr-nonempty
language: python
rule:
  pattern: '[ $DEP $$$REST ]'
  inside:
    kind: keyword_argument
    has:
      field: name
      regex: "^{deps_attribute}$"
    inside:
      pattern:
        context: rust_library($$$)
        selector: argument_list
constraints:
  DEP:
    kind: string
fix: |
  [
      # keep sorted
      $DEP
      $$$REST
  ]
""",
    ]


def ensure(args: Args) -> bool:
    return execute(_ensure_attr_rules(args), args.package, out=args.output)


def add(args: Args, deps: list[str]) -> bool:
    if args.dev:
        deps_attribute = "test_deps"
    elif args.bin:
        deps_attribute = "bin_deps"
    else:
        deps_attribute = "deps"
    add_dep = f"""
id: add-dep
language: python
rule:
  pattern: >
      [ $$$DEPS ]
  inside:
    kind: keyword_argument
    has:
      field: name
      regex: "^{deps_attribute}$"
    inside:
      pattern:
        context: rust_library($$$)
        selector: argument_list
fix: >
  [
      $$$DEPS
      {COMMA.join([f'"{dep}"' for dep in deps])}
  ]
"""
    rules = _ensure_attr_rules(args) + [add_dep]
    return execute(rules, args.package, out=args.output)


def remove(args: Args, deps: list[str]):
    if args.dev:
        deps_attribute = "test_deps"
    elif args.bin:
        deps_attribute = "bin_deps"
    else:
        deps_attribute = "deps"
    remove_dep = lambda dep: (
        f"""
id: remove-dep
language: python
rule:
  pattern: >
    "{dep}"
  inside:
    kind: list
    inside:
      kind: keyword_argument
      has:
        field: name
        regex: "^{deps_attribute}$"
      inside:
        pattern:
          context: rust_library($$$)
          selector: argument_list
fix:
  template: ''
  expandEnd:
    regex: ","

"""
    )
    rules = _ensure_attr_rules(args) + [remove_dep(d) for d in deps]
    return execute(rules, args.package, out=args.output)
