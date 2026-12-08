# Copyright (C) 2026 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0

import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest


class CargoSelectionTest(unittest.TestCase):
    def setUp(self):
        self.temporary = tempfile.TemporaryDirectory()
        self.addCleanup(self.temporary.cleanup)
        self.root = Path(self.temporary.name)
        self.bin = self.root / "bin"
        self.bin.mkdir()
        (self.root / "tools").mkdir()
        (self.root / "tools/ci_tests.py").write_text("")
        self.executable("bin/git", '#!/bin/sh\nprintf "%s\\n" "$FAKE_ROOT"\n')
        self.executable("bin/bargo", "#!/bin/sh\nexit 0\n")
        self.executable("bin/buck2", "#!/bin/sh\necho '{\"ainc.oss_repo\": true}'\n")
        self.executable(
            "bin/cargo",
            f"#!{sys.executable}\n"
            "import json, os, sys\n"
            "with open(os.environ['CARGO_CALLS'], 'a') as output:\n"
            "    output.write(json.dumps(sys.argv[1:]) + '\\n')\n",
        )

    def executable(self, name, contents):
        path = self.root / name
        path.write_text(contents)
        path.chmod(0o755)

    def run_ci(self):
        calls = self.root / "calls.jsonl"
        env = {
            **os.environ,
            "PATH": str(self.bin) + os.pathsep + os.environ["PATH"],
            "FAKE_ROOT": str(self.root),
            "CARGO_CALLS": str(calls),
        }
        result = subprocess.run(["bash", os.environ["CI_SCRIPT"]], env=env, capture_output=True, text=True)
        return result, [json.loads(line) for line in calls.read_text().splitlines()]

    def test_every_target_is_built_and_tested(self):
        result, calls = self.run_ci()
        self.assertEqual(result.returncode, 0, result.stderr)
        build = next(call for call in calls if call[0] == "build")
        tests = next(call for call in calls if call[0] == "test")
        self.assertIn("--all-targets", build)
        for call in (build, tests):
            self.assertIn("--workspace", call)
            self.assertIn("--locked", call)
            self.assertFalse(any(arg.startswith("--exclude") for arg in call))

    def test_published_crates_are_packaged_without_uploading(self):
        result, calls = self.run_ci()
        self.assertEqual(result.returncode, 0, result.stderr)
        publish = next(call for call in calls if call[0] == "publish")
        for flag in ("--dry-run", "--workspace", "--locked"):
            self.assertIn(flag, publish)


if __name__ == "__main__":
    unittest.main()
