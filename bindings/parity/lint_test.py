# Copyright (C) 2026 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0

import os
import subprocess
import tempfile
import unittest
from pathlib import Path


class DeclarationLint(unittest.TestCase):
    def setUp(self):
        self.root = Path(self.enterContext(tempfile.TemporaryDirectory()))
        self.stub = self.root / "stub"
        self.pyi = self.root / "golf_py.pyi"
        self.pyi.write_text("class Axis:\n    def moved(self, location): ...\n")
        (self.root / "golf_js.d.ts").write_text("export class Axis {\n  moved(location: Location): Axis;\n}\n")
        self.stub.write_text('#!/bin/sh\ncat "$STUB_OUTPUT"\n')
        self.stub.chmod(0o755)

    def run_lint(self):
        return subprocess.run(
            [os.environ["LINT_COMMAND"], str(self.stub), str(self.pyi), str(self.root)],
            env={**os.environ, "STUB_OUTPUT": str(self.pyi)},
            capture_output=True,
            text=True,
        )

    def test_matching_current_declarations_pass_without_modifying_sources(self):
        before = self.pyi.read_bytes()
        result = self.run_lint()
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(self.pyi.read_bytes(), before)

    def test_stale_stub_and_declaration_mismatch_are_both_reported(self):
        self.stub.write_text('#!/bin/sh\nprintf "class Old: ...\\n"\n')
        (self.root / "golf_js.d.ts").write_text("export class Axis {\n}\n")
        result = self.run_lint()
        self.assertEqual(result.returncode, 1)
        self.assertIn("stale Python declarations", result.stderr)
        self.assertIn("Axis.moved: only in Python", result.stderr)

    def test_generator_failure_is_not_mistaken_for_matching_empty_output(self):
        self.stub.write_text("#!/bin/sh\nexit 1\n")
        self.pyi.write_text("")
        (self.root / "golf_js.d.ts").write_text("")
        result = self.run_lint()
        self.assertEqual(result.returncode, 1)
        self.assertIn("declaration generation failed", result.stderr)
