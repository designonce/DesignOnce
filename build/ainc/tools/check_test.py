# Copyright (C) 2026 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0

import os
import stat
import subprocess
import tempfile
import unittest
from pathlib import Path

# Answers buck2's subcommands from files in $FAKE: bxl_out, bxl_exit, uquery_out, build_out, and for
# the rustdoc step doc_uquery_out and doc_build_exit. Records the bxl arguments in $FAKE/bxl_args,
# the rustdoc query in $FAKE/doc_query and the rustdoc build's arguments in $FAKE/doc_build_args.
FAKE_BUCK2 = """#!/usr/bin/env bash
case "$1" in
  root) echo "$FAKE" ;;
  bxl)
    shift
    case "$*" in
      *--use-clippy=true*) kind=clippy ;;
      *) kind=bxl ;;
    esac
    printf '%s\\n' "$@" > "$FAKE/${kind}_args"
    printf '%s\\n' "$*" >> "$FAKE/bxl_calls"
    if [[ "$kind" = bxl && -f "$FAKE/require_overlap" ]]; then
      for i in {1..1000}; do
        [[ -f "$FAKE/clippy_args" && -f "$FAKE/doc_query" && -f "$FAKE/python_query" ]] && break
        sleep 0.01
      done
      [[ -f "$FAKE/clippy_args" && -f "$FAKE/doc_query" && -f "$FAKE/python_query" ]] || exit 1
    fi
    cat "$FAKE/${kind}_out" 2>/dev/null
    exit "$(cat "$FAKE/${kind}_exit" 2>/dev/null || echo 0)" ;;
  audit)
    if [ "$2" = config ]; then echo '{"ainc.ci_cells": "root oss"}'
    else printf 'header\\nroot//pkg:target\\n'; fi ;;
  uquery)
    case "$2" in
      *rust_library*) printf '%s\\n' "$2" > "$FAKE/doc_query"; cat "$FAKE/doc_uquery_out" 2>/dev/null || true ;;
      *) touch "$FAKE/python_query"; cat "$FAKE/uquery_out" 2>/dev/null || true ;;
    esac ;;
  build)
    case "$*" in
      *"[doc]"*)
        shift; printf '%s\\n' "$@" > "$FAKE/doc_build_args"
        exit "$(cat "$FAKE/doc_build_exit" 2>/dev/null || echo 0)" ;;
      *) cat "$FAKE/build_out" 2>/dev/null
        exit "$(cat "$FAKE/build_exit" 2>/dev/null || echo 0)" ;;
    esac ;;
  *) echo "fake buck2: unexpected $*" >&2; exit 2 ;;
esac
"""


class CheckSh(unittest.TestCase):
    def setUp(self):
        self._tmp = tempfile.TemporaryDirectory()
        self.fake = Path(self._tmp.name)
        buck2 = self.fake / "bin" / "buck2"
        buck2.parent.mkdir()
        buck2.write_text(FAKE_BUCK2)
        buck2.chmod(buck2.stat().st_mode | stat.S_IEXEC)
        self.check_sh = os.path.abspath(os.environ["CHECK_SH"])

    def tearDown(self):
        self._tmp.cleanup()

    def write(self, name: str, text: str) -> Path:
        path = self.fake / name
        path.write_text(text)
        return path

    def run_check(self, *args: str) -> int:
        env = dict(os.environ, FAKE=str(self.fake), PATH=f"{self.fake / 'bin'}:{os.environ['PATH']}")
        return subprocess.run(["bash", self.check_sh, *args], env=env, capture_output=True).returncode

    def bxl_args(self) -> list[str]:
        return (self.fake / "bxl_args").read_text().splitlines()

    def test_no_diagnostics_passes(self):
        empty = self.write("empty.txt", "")
        self.write("bxl_out", f"{empty}\n")
        self.assertEqual(self.run_check(), 0)

    def test_a_warning_fails(self):
        warning = self.write("warning.txt", "warning: unused variable\n")
        self.write("bxl_out", f"{warning}\n")
        self.assertEqual(self.run_check(), 1)

    def test_an_error_fails(self):
        error = self.write("error.txt", "error: mismatched types\n")
        self.write("bxl_out", f"{error}\n")
        self.assertEqual(self.run_check(), 1)

    def test_a_failed_build_fails(self):
        self.write("bxl_out", "fail:root//pkg:target\n")
        self.assertEqual(self.run_check(), 1)

    def test_a_failed_bxl_fails(self):
        self.write("bxl_exit", "1")
        self.assertEqual(self.run_check(), 1)

    def test_default_targets_and_clippy_flag(self):
        self.assertEqual(self.run_check("--clippy"), 0)
        args = self.bxl_args()
        self.assertEqual(args[args.index("--target") + 1], "root//... + oss//...")
        self.assertNotIn("--use-clippy=true", args)
        self.assertIn("--use-clippy=true", (self.fake / "clippy_args").read_text().splitlines())

    def test_clippy_also_checks_compiler_warnings_in_other_configurations(self):
        warning = self.write("warning.txt", "warning: unused Windows constant\n")
        self.write("bxl_out", f"{warning}\n")
        self.assertEqual(self.run_check("--clippy"), 1)
        calls = (self.fake / "bxl_calls").read_text().splitlines()
        self.assertEqual(len(calls), 2)
        self.assertEqual(sum("--use-clippy=true" in call for call in calls), 1)

    def test_checks_overlap(self):
        self.write("require_overlap", "")
        self.assertEqual(self.run_check("--clippy"), 0)

    def test_clippy_failure_does_not_hide_other_diagnostics(self):
        self.write("clippy_exit", "1")
        warning = self.write("warning.txt", "warning: unused constant\n")
        self.write("bxl_out", f"{warning}\n")
        self.write("uquery_out", "oss//pkg:lib\n")
        types = self.write("types.json", '{"errors": [{"description": "wrong type"}]}')
        self.write("build_out", f"oss//pkg:lib[typecheck] {types}\n")
        env = dict(os.environ, FAKE=str(self.fake), PATH=f"{self.fake / 'bin'}:{os.environ['PATH']}")
        result = subprocess.run(["bash", self.check_sh, "--clippy"], env=env, capture_output=True, text=True)
        self.assertEqual(result.returncode, 1)
        self.assertIn("Clippy BXL failed", result.stderr)
        self.assertIn("unused constant", result.stdout)
        self.assertIn("wrong type", result.stdout)

    def test_clippy_failure_alone_fails(self):
        self.write("clippy_exit", "1")
        self.assertEqual(self.run_check("--clippy"), 1)

    def test_clippy_warnings_fail_after_a_clean_compiler_check(self):
        warning = self.write("clippy.txt", "warning: redundant closure\n")
        self.write("clippy_out", f"{warning}\n")
        self.assertEqual(self.run_check("--use-clippy=true"), 1)

    def test_root_cell_patterns_are_written_with_the_cell_name(self):
        # in a bxl script, // would mean the script's own cell
        self.run_check("//example/... + oss//golf/...")
        args = self.bxl_args()
        self.assertEqual(args[args.index("--target") + 1], "root//example/... + oss//golf/...")

    def test_failed_python_build_without_diagnostics_fails(self):
        self.write("uquery_out", "oss//build/ainc/python:lib\n")
        self.write("build_exit", "1")
        self.assertEqual(self.run_check("--clippy"), 1)

    def test_python_type_errors_fail(self):
        self.write("uquery_out", "oss//build/ainc/python:lib\n")
        result = self.write("typecheck.json", '{"errors": [{"description": "bad"}]}')
        self.write("build_out", f"oss//build/ainc/python:lib[typecheck] {result}\n")
        self.assertEqual(self.run_check(), 1)

    def test_no_python_type_errors_passes(self):
        self.write("uquery_out", "oss//build/ainc/python:lib\n")
        result = self.write("typecheck.json", '{"errors": []}')
        self.write("build_out", f"oss//build/ainc/python:lib[typecheck] {result}\n")
        self.assertEqual(self.run_check(), 0)

    def test_rust_targets_are_documented(self):
        self.write("doc_uquery_out", "oss//golf:golf\n")
        self.assertEqual(self.run_check(), 0)
        args = (self.fake / "doc_build_args").read_text().splitlines()
        self.assertIn("oss//golf:golf[doc]", args)
        self.assertEqual(args[args.index("--materializations") + 1], "none")

    def test_test_binaries_are_not_documented(self):
        self.run_check()
        self.assertIn("- attrfilter(rustc_flags, '--test',", (self.fake / "doc_query").read_text())

    def test_a_rustdoc_warning_fails(self):
        self.write("doc_uquery_out", "oss//golf:golf\n")
        self.write("doc_build_exit", "1")
        self.assertEqual(self.run_check(), 1)


if __name__ == "__main__":
    unittest.main()
