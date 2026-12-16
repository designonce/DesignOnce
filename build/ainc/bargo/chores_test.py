# Copyright (C) 2026 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0

import contextlib
import io
import os
import subprocess
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

from buck2.ainc.bargo import chores


class RunAndUndo(unittest.TestCase):
    """run_and_undo in a new git repo, with a committed file, a modified file and an untracked file
    under the pathspec, and a committed file outside it."""

    def setUp(self):
        self._tmp = tempfile.TemporaryDirectory()
        self.root = Path(self._tmp.name)
        self.git("init", "-q")
        for path, text in [("gen/clean", "clean\n"), ("gen/modified", "committed\n"), ("other", "other\n")]:
            self.write(path, text)
        self.git("add", ".")
        self.git("-c", "user.name=test", "-c", "user.email=test@example.com", "commit", "-q", "-m", "files")
        self.write("gen/modified", "modified\n")
        self.write("gen/untracked", "untracked\n")

    def tearDown(self):
        self._tmp.cleanup()

    def git(self, *args: str):
        subprocess.run(["git", *args], cwd=self.root, check=True)

    def write(self, path: str, text: str):
        (self.root / path).parent.mkdir(parents=True, exist_ok=True)
        (self.root / path).write_text(text)

    def read(self, path: str) -> str | None:
        file = self.root / path
        return file.read_text() if file.exists() else None

    def test_puts_back_every_kind_of_change(self):
        def run() -> bool:
            self.write("gen/clean", "changed\n")
            self.write("gen/modified", "changed\n")
            (self.root / "gen/untracked").unlink()
            self.write("gen/new", "new\n")
            return True

        passed, changed = chores.run_and_undo(self.root, run, ["gen"])
        self.assertTrue(passed)
        self.assertEqual(changed, ["gen/clean", "gen/modified", "gen/new", "gen/untracked"])
        self.assertEqual(self.read("gen/clean"), "clean\n")
        self.assertEqual(self.read("gen/modified"), "modified\n")
        self.assertEqual(self.read("gen/untracked"), "untracked\n")
        self.assertIsNone(self.read("gen/new"))

    def test_leaves_files_outside_the_pathspec(self):
        def run() -> bool:
            self.write("other", "changed\n")
            return False

        passed, changed = chores.run_and_undo(self.root, run, ["gen"])
        self.assertFalse(passed)
        self.assertEqual(changed, [])
        self.assertEqual(self.read("other"), "changed\n")

    def test_no_changes(self):
        passed, changed = chores.run_and_undo(self.root, lambda: True, ["gen"])
        self.assertTrue(passed)
        self.assertEqual(changed, [])
        self.assertEqual(self.read("gen/modified"), "modified\n")

    def test_puts_back_files_when_run_raises(self):
        def run() -> bool:
            self.write("gen/clean", "changed\n")
            raise RuntimeError("interrupted")

        with self.assertRaises(RuntimeError):
            chores.run_and_undo(self.root, run, ["gen"])
        self.assertEqual(self.read("gen/clean"), "clean\n")


class PullRequestChecks(unittest.TestCase):
    def test_declaration_test_replaces_only_the_pr_check(self):
        check = unittest.mock.Mock(return_value=True)
        with (
            patch.dict(os.environ, BARGO_CI_SKIP_BINDING_DECLARATIONS="1", GITHUB_EVENT_NAME="pull_request"),
            patch.object(chores.cells, "project_root", return_value=Path(".")),
            patch.object(chores, "dirty_files", return_value=[]),
            patch.object(chores, "chores", return_value=[chores.Chore("binding_declarations", check)]),
        ):
            self.assertTrue(chores.run(chores.Level.CHECK))
            check.assert_not_called()
            self.assertTrue(chores.run(chores.Level.SAFE))
            check.assert_called_once_with(chores.Level.SAFE)
            os.environ["GITHUB_EVENT_NAME"] = "push"
            self.assertTrue(chores.run(chores.Level.CHECK))
            check.assert_called_with(chores.Level.CHECK)

    def test_only_selected_checks_are_skipped_and_reported(self):
        calls = []
        names = ["generated files", "plugin_marketplaces", "other"]
        steps = [chores.Chore(name, check=lambda _, name=name: calls.append(name) or True) for name in names]
        with (
            patch.dict(os.environ, GITHUB_EVENT_NAME="pull_request"),
            patch.object(chores.cells, "project_root", return_value=Path(".")),
            patch.object(chores, "dirty_files", return_value=[]),
            patch.object(chores, "chores", return_value=steps),
        ):
            for level, event, cargo, marketplace, skipped in (
                (chores.Level.CHECK, "pull_request", "1", "1", names[:2]),
                (chores.Level.CHECK, "pull_request", "1", "", names[:1]),
                (chores.Level.CHECK, "pull_request", "", "1", names[1:2]),
                (chores.Level.CHECK, "pull_request", "", "", []),
                (chores.Level.SAFE, "pull_request", "1", "1", []),
                (chores.Level.FIX, "pull_request", "1", "1", []),
                (chores.Level.CHECK, "push", "1", "1", []),
                (chores.Level.CHECK, "workflow_dispatch", "1", "1", []),
            ):
                calls.clear()
                os.environ.update(
                    GITHUB_EVENT_NAME=event,
                    BARGO_CI_SKIP_CARGO_SYNC=cargo,
                    BARGO_CI_SKIP_PLUGIN_MARKETPLACES=marketplace,
                )
                with (
                    self.subTest(level=level, event=event, skipped=skipped),
                    contextlib.redirect_stderr(io.StringIO()) as output,
                ):
                    self.assertTrue(chores.run(level))
                    self.assertEqual(calls, [name for name in names if name not in skipped])
                    for name in skipped:
                        self.assertIn(f"skipped {name}", output.getvalue())


class Generators(unittest.TestCase):
    """Each generator's check runs at --check and its fix otherwise, from the project root."""

    def setUp(self):
        self._tmp = tempfile.TemporaryDirectory()
        self.root = Path(self._tmp.name)
        self._root = chores.cells.project_root
        chores.cells.project_root = lambda: self.root

    def tearDown(self):
        chores.cells.project_root = self._root
        self._tmp.cleanup()

    def test_check_and_fix_run_their_own_commands(self):
        [generator] = chores.generators(
            {
                "notes_fix": "sh -c 'echo fixed > notes.txt'",
                "notes_check": "sh -c 'test -f notes.txt'",
            }
        )
        self.assertEqual(generator.name, "notes")
        self.assertEqual(generator.fix_level, chores.Level.SAFE)
        self.assertFalse(generator.check(chores.Level.CHECK))
        self.assertFalse((self.root / "notes.txt").exists())
        self.assertTrue(generator.fix(chores.Level.SAFE))
        self.assertEqual((self.root / "notes.txt").read_text(), "fixed\n")
        self.assertTrue(generator.check(chores.Level.CHECK))

    def test_a_generator_needs_both_commands(self):
        with self.assertRaises(ValueError):
            chores.generators({"notes_fix": "true"})
        with self.assertRaises(ValueError):
            chores.generators({"notes": "true"})
        self.assertEqual(chores.generators({}), [])


class Order(unittest.TestCase):
    def test_generators_run_around_formatting(self):
        saved = (chores.header_tool, chores.lint.checks, chores.cells.config_section, chores.cells.oss_root)
        chores.header_tool = lambda: Path("add_copyright_header.py")
        chores.lint.checks = lambda: {}
        chores.cells.config_section = lambda section: (
            {
                "notes_fix": "true",
                "notes_check": "true",
                "golf_guidance_fix": "true",
                "golf_guidance_check": "true",
            }
            if section == "ainc_generators"
            else {}
        )
        chores.cells.oss_root = lambda: Path("oss")
        try:
            names = [chore.name for chore in chores.chores()]
        finally:
            chores.header_tool, chores.lint.checks, chores.cells.config_section, chores.cells.oss_root = saved
        self.assertLess(names.index("generated files"), names.index("notes"))
        self.assertLess(names.index("notes"), names.index("formatting and ruff lints"))
        # It reads files the formatter may rewrite.
        self.assertLess(names.index("formatting and ruff lints"), names.index("golf_guidance"))


class ChangedFiles(unittest.TestCase):
    def test_changed_files(self):
        before = {"a": b"1", "b": b"2", "gone": None}
        after = {"a": b"1", "b": b"3", "c": b"4"}
        # "gone" was deleted before and is now back as in git's index
        self.assertEqual(chores.changed_files(before, after), ["b", "c", "gone"])


class FormattingDiagnostics(unittest.TestCase):
    def test_failed_formatter_output_is_live_and_repeated_in_summary(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            buck2 = root / "buck2"
            buck2.write_text(
                "#!/bin/sh\n"
                "printf '%s\\n' 'F841 Local variable `total` is assigned to but never used'\n"
                "printf '%s\\n' '  --> golf/src/x.py:144:9' >&2\n"
                "exit 1\n"
            )
            buck2.chmod(0o755)
            output = io.StringIO()
            steps = [
                chores.Chore("formatting and ruff lints", check=chores.fmt),
                chores.Chore("later check", check=lambda _: True),
            ]
            with (
                patch.dict(os.environ, PATH=f"{root}:{os.environ['PATH']}"),
                patch.object(chores.cells, "project_root", return_value=root),
                patch.object(chores, "dirty_files", return_value=[]),
                patch.object(chores, "chores", return_value=steps),
                contextlib.redirect_stderr(output),
            ):
                self.assertFalse(chores.run(chores.Level.CHECK))
            before_summary, summary = output.getvalue().split("==> summary")
            for part in (before_summary, summary):
                self.assertIn("F841", part)
                self.assertIn("golf/src/x.py:144:9", part)
            self.assertIn("FAILED  formatting and ruff lints", summary)
            self.assertIn("ok      later check", summary)

    def test_successful_formatter_output_is_not_repeated(self):
        output = io.StringIO()
        steps = [chores.Chore("formatting", check=lambda _: chores.StepResult(True, "all formatted"))]
        with (
            patch.object(chores.cells, "project_root", return_value=Path(".")),
            patch.object(chores, "dirty_files", return_value=[]),
            patch.object(chores, "chores", return_value=steps),
            contextlib.redirect_stderr(output),
        ):
            self.assertTrue(chores.run(chores.Level.CHECK))
        self.assertNotIn("all formatted", output.getvalue())


if __name__ == "__main__":
    unittest.main()
