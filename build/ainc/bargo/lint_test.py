# Copyright (C) 2026 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0

import subprocess
import unittest
from pathlib import Path
from unittest.mock import call, patch

from buck2.ainc.bargo import cells, chores, lint


class RepositoryLint(unittest.TestCase):
    def setUp(self):
        self.config = {"docs": 'checker "api guide.md"', "architecture": "architecture-check"}
        self.root = Path("/checkout")
        self.enterContext(patch.object(lint.cells, "project_root", return_value=self.root))
        self.enterContext(
            patch.object(
                lint.cells, "config_section", side_effect=lambda section: self.config if section == "ainc_lints" else {}
            )
        )
        self.execute = self.enterContext(patch.object(lint.subprocess, "run"))
        self.execute.return_value = subprocess.CompletedProcess([], 0)

    def test_reports_failure_and_still_runs_later_checks(self):
        self.execute.side_effect = [subprocess.CompletedProcess([], 1), subprocess.CompletedProcess([], 0)]
        self.assertFalse(lint.run([]))
        self.assertEqual(
            self.execute.call_args_list,
            [call(["checker", "api guide.md"], cwd=self.root), call(["architecture-check"], cwd=self.root)],
        )

    def test_named_selection_and_unknown_names(self):
        self.assertTrue(lint.run(["architecture"]))
        self.execute.assert_called_once_with(["architecture-check"], cwd=self.root)
        self.execute.reset_mock()
        self.assertFalse(lint.run(["typo"]))
        self.execute.assert_not_called()

    def test_empty_registry_cannot_silently_pass(self):
        self.config.clear()
        self.assertFalse(lint.run([]))
        self.execute.assert_not_called()

    def test_chores_includes_the_same_registered_checks(self):
        self.enterContext(patch.object(lint.cells, "oss_root", return_value=self.root))
        plan = {chore.name: chore for chore in chores.chores()}
        for name in self.config:
            self.assertIsNone(plan[name].fix)
            check = plan[name].check
            assert check is not None
            self.assertTrue(check(chores.Level.CHECK))
        self.assertEqual(
            self.execute.call_args_list,
            [call(("checker", "api guide.md"), cwd=self.root), call(("architecture-check",), cwd=self.root)],
        )

    def test_chores_runs_test_targets_once_with_automatic_fixes_before_generation(self):
        self.config["test_targets"] = "buck2 run --console=none -v0 oss//tools:test_targets"
        self.enterContext(patch.object(lint.cells, "oss_root", return_value=self.root))
        plan = chores.chores()
        entries = [chore for chore in plan if chore.name == "test_targets"]
        self.assertEqual(len(entries), 1)
        entry = entries[0]
        self.assertLess(plan.index(entry), next(i for i, chore in enumerate(plan) if chore.name == "generated files"))
        assert entry.check is not None and entry.fix is not None
        self.assertTrue(entry.check(chores.Level.CHECK))
        self.assertTrue(entry.fix(chores.Level.SAFE))
        command = ("buck2", "run", "--console=none", "-v0", "oss//tools:test_targets")
        self.assertEqual(
            self.execute.call_args_list,
            [
                call(command, cwd=self.root),
                call((*command, "--", "--fix-unit-tests"), cwd=self.root),
            ],
        )


class ConfigFromProjectRoot(unittest.TestCase):
    def test_subdirectory_invocations_read_the_project_configuration(self):
        cells.config_section.cache_clear()
        self.addCleanup(cells.config_section.cache_clear)
        root = Path("/checkout")
        with (
            patch.object(cells, "project_root", return_value=root),
            patch.object(
                cells, "run", return_value=subprocess.CompletedProcess([], 0, b'{"ainc_lints.docs":"check-docs"}')
            ) as execute,
        ):
            self.assertEqual(cells.config_section("ainc_lints"), {"docs": "check-docs"})
            execute.assert_called_once_with(
                ["buck2", "audit", "config", "--json", "ainc_lints"], cwd=root, stdout=subprocess.PIPE, check=True
            )
